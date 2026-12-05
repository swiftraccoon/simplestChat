//! Chat history over the socket: pages and read markers, the room's retention
//! choice, edits, pins, removals and reactions, each committed to the saved
//! history before the room sees it.

use super::*;

/// Removes a public message's attachments.
const DELETE_EPHEMERAL_ATTACHMENTS: &str =
    "DELETE FROM attachments WHERE room_id=$1 AND ephemeral_message_id=$2";

impl RoomManager {
    pub(super) async fn chat_history<'a>(
        &self,
        request: &SocialRequest<'a>,
        room: HeldRoom<'a>,
        query: history::HistoryQuery,
    ) -> Result<SocialResponse, RoomError> {
        let room_id = request.room_id;
        let participant_id = request.participant_id;
        let actor_authenticated = request.actor_authenticated;
        let days = room
            .settings
            .as_ref()
            .map_or(0, |settings| settings.history_retention_days);
        query
            .validate()
            .map_err(|message| Refusal::Invalid(message.into()))?;
        if days == 0 || !room.persisted {
            return Ok(SocialResponse::GetChatHistory(history::HistoryPage {
                messages: Vec::new(),
                next_cursor: None,
                newer_cursor: None,
                first_unread_message_id: None,
                read_message_id: None,
                retention_days: 0,
            }));
        }
        let pool = self
            .db_pool
            .as_ref()
            .ok_or_else(|| Refusal::Unavailable("History unavailable".into()))?;
        let account = actor_authenticated.then(|| participant_id.as_uuid());
        let released = release(room);
        let mut page = tokio::time::timeout(
            control::PERSISTENCE_TIMEOUT,
            history::page(
                pool,
                &history::public_conversation(room_id.as_str()),
                account,
                days,
                &query,
            ),
        )
        .await
        .map_err(|_| Refusal::TimedOut("History request timed out".into()))??;
        let room = request.reacquire(released).await?;
        let actor = request.actor(&room)?;
        page.messages = page
            .messages
            .into_iter()
            .filter(|message| !actor.social.ignored.contains(&message.participant_id))
            .map(|message| message_for_viewer(message, room.persisted, actor))
            .collect();
        Ok(SocialResponse::GetChatHistory(page))
    }

    pub(super) async fn mark_chat_read<'a>(
        &self,
        request: &SocialRequest<'a>,
        room: HeldRoom<'a>,
        message_id: &MessageId,
    ) -> Result<SocialResponse, RoomError> {
        let room_id = request.room_id;
        let participant_id = request.participant_id;
        let actor_authenticated = request.actor_authenticated;
        if !actor_authenticated
            || !room.persisted
            || !room
                .settings
                .as_ref()
                .is_some_and(|settings| settings.history_retention_days > 0)
        {
            return Err(Refusal::Unavailable("Saved room history is unavailable".into()).into());
        }
        let account = participant_id.as_uuid();
        let message = message_id.as_uuid();
        let pool = self
            .db_pool
            .as_ref()
            .ok_or_else(|| Refusal::Unavailable("History unavailable".into()))?;
        let released = release(room);
        let read = tokio::time::timeout(
            control::PERSISTENCE_TIMEOUT,
            history::mark_read(
                pool,
                &history::public_conversation(room_id.as_str()),
                account,
                message,
            ),
        )
        .await
        .map_err(|_| {
            warn!(room = %room_id.log_handle(), "Read marker save timed out");
            Refusal::TimedOut("Read marker may not have been saved".into())
        })?
        .map_err(|error| {
            if matches!(error, RoomError::Database(sqlx::Error::RowNotFound)) {
                Refusal::Unavailable("Message unavailable".into()).into()
            } else {
                control::Save::ReadMarker.failure(room_id, error)
            }
        })?;
        drop(request.reacquire(released).await?);
        Ok(SocialResponse::MarkChatRead {
            read_message_id: Some(read.read_message_id),
        })
    }

    pub(super) async fn set_room_history<'a>(
        &self,
        request: &SocialRequest<'a>,
        room: HeldRoom<'a>,
        retention_days: i64,
    ) -> Result<SocialResponse, RoomError> {
        require_role(request.actor_role, roles::Role::Owner)?;
        let room_id = request.room_id;
        if !room.persisted {
            return Err(Refusal::Forbidden("Only saved rooms can keep chat history".into()).into());
        }
        if !history::ROOM_HISTORY_RETENTION_DAYS.contains(&retention_days) {
            return Err(Refusal::Invalid("Choose off, 1, 7, 30 or 90 days".into()).into());
        }
        let pool = self
            .db_pool
            .as_ref()
            .ok_or_else(|| Refusal::Unavailable("History unavailable".into()))?;
        let released = release(room);
        request
            .persist(
                self,
                &released,
                history::set_retention(pool, room_id.as_str(), retention_days),
            )
            .await?;
        let mut room = request.reacquire(released).await?;
        let settings = room
            .settings
            .as_mut()
            .ok_or_else(|| Refusal::Unavailable("Room settings unavailable".into()))?;
        settings.history_retention_days = retention_days;
        let settings = RoomSettingsView::from(&*settings);
        room.broadcast_all(&ServerMessage::RoomSettingsChanged { settings });
        if retention_days == 0 {
            room.social.pins.clear();
        }
        publish_pins(&room)?;
        Ok(SocialResponse::SetRoomHistory { retention_days })
    }

    pub(super) async fn edit_chat_message<'a>(
        &self,
        request: &SocialRequest<'a>,
        mut room: HeldRoom<'a>,
        message_id: &MessageId,
        edit: history::EditRequest,
    ) -> Result<SocialResponse, RoomError> {
        let room_id = request.room_id;
        let participant_id = request.participant_id;
        let expected_sender = request.expected_sender;
        let actor_authenticated = request.actor_authenticated;
        let account: Uuid = participant_id.as_uuid();
        let actor = Self::participant_for_sender(&room, participant_id, expected_sender)?;
        let guest_session = (!actor.authenticated).then_some(actor.media_session_id);
        let mut edited = prepare_edit(&room, actor, message_id, &edit)?;
        let keeps_history = room.persisted
            && room
                .settings
                .as_ref()
                .is_some_and(|s| s.history_retention_days > 0);
        if edited.is_none() && keeps_history {
            let pool = self
                .db_pool
                .as_ref()
                .ok_or_else(|| Refusal::Unavailable("History unavailable".into()))?;
            let released = release(room);
            let found = tokio::time::timeout(
                control::PERSISTENCE_TIMEOUT,
                history::lookup_public(pool, room_id.as_str(), message_id),
            )
            .await
            .map_err(|_| Refusal::TimedOut("History request timed out".into()))??;
            edited = found.map(|(message, _)| message);
            room = request.reacquire(released).await?;
        }
        let mut edited =
            edited.ok_or_else(|| Refusal::Unavailable("Message unavailable".into()))?;
        if edited.participant_id != *participant_id {
            return Err(Refusal::Forbidden("Only the author can edit this message".into()).into());
        }
        // The pool a durable edit is saved through; any other edit is applied
        // in memory only.
        let durable = self.db_pool.as_ref().filter(|_| {
            if let Some(peer) = &edited.recipient_id {
                actor_authenticated && room.participants.get(peer).is_some_and(|p| p.authenticated)
            } else {
                keeps_history
            }
        });
        if let Some(pool) = durable {
            let released = release(room);
            edited = request
                .persist(
                    self,
                    &released,
                    history::edit_saved(
                        pool,
                        Some(room_id.as_str()),
                        account,
                        guest_session,
                        &edited,
                        &edit,
                    ),
                )
                .await?;
            self.account_updates().private_message(&edited);
            room = request.reacquire(released).await?;
        } else {
            history::apply_edit(&mut edited, &edit)
                .map_err(|message| Refusal::Invalid(message.into()))?;
        }
        publish_edit(&mut room, &edited)?;
        drop(self.schedule_inbox_edit(&edited));
        let actor = request.actor(&room)?;
        Ok(SocialResponse::EditChatMessage {
            message: message_for_viewer(edited, room.persisted, actor),
        })
    }

    /// Lists the pins, after applying `change` (a message to pin or unpin) when
    /// a moderator asked for one.
    pub(super) async fn pinned_messages<'a>(
        &self,
        request: &SocialRequest<'a>,
        mut room: HeldRoom<'a>,
        change: Option<(&MessageId, bool)>,
    ) -> Result<SocialResponse, RoomError> {
        if change.is_some() {
            require_role(request.actor_role, roles::Role::Moderator)?;
        }
        let room_id = request.room_id;
        let participant_id = request.participant_id;
        let expected_sender = request.expected_sender;
        let durable = room.persisted
            && room
                .settings
                .as_ref()
                .is_some_and(|s| s.history_retention_days > 0);
        if durable {
            let pool = self
                .db_pool
                .as_ref()
                .ok_or_else(|| Refusal::Unavailable("History unavailable".into()))?;
            let released = release(room);
            if let Some((message, pinned)) = change {
                request
                    .persist(
                        self,
                        &released,
                        history::set_pin(pool, room_id.as_str(), message, pinned),
                    )
                    .await?;
            }
            let pins = tokio::time::timeout(
                control::PERSISTENCE_TIMEOUT,
                history::pinned_messages(pool, room_id.as_str()),
            )
            .await
            .map_err(|_| Refusal::TimedOut("Pinned messages request timed out".into()))??;
            room = request.reacquire(released).await?;
            room.social.pins = pins;
        } else if let Some((message, pinned)) = change {
            if pinned && !room.social.pins.iter().any(|m| m.message_id == *message) {
                if room.social.pins.len() >= 3 {
                    return Err(Refusal::Forbidden(
                        "Unpin a message before pinning another; rooms keep up to three".into(),
                    )
                    .into());
                }
                let original = room
                    .social
                    .history
                    .iter()
                    .find(|entry| {
                        entry.message.message_id == *message
                            && entry.message.recipient_id.is_none()
                            && entry.message.removed_at.is_none()
                    })
                    .ok_or_else(|| Refusal::Unavailable("Public message unavailable".into()))?
                    .message
                    .clone();
                room.social.pins.insert(0, original);
            } else if !pinned {
                room.social.pins.retain(|m| m.message_id != *message);
            }
        }
        if change.is_some() {
            publish_pins(&room)?;
        }
        let actor = Self::participant_for_sender(&room, participant_id, expected_sender)?;
        let messages: Vec<_> = room
            .social
            .pins
            .iter()
            .filter(|message| !actor.social.ignored.contains(&message.participant_id))
            .map(|message| message_for_viewer(message.clone(), room.persisted, actor))
            .collect();
        Ok(if change.is_some() {
            SocialResponse::SetPinnedMessage { messages }
        } else {
            SocialResponse::GetPinnedMessages { messages }
        })
    }

    pub(super) async fn remove_chat_message<'a>(
        &self,
        request: &SocialRequest<'a>,
        mut room: HeldRoom<'a>,
        message_id: &MessageId,
    ) -> Result<SocialResponse, RoomError> {
        require_role(request.actor_role, roles::Role::Moderator)?;
        let room_id = request.room_id;
        let participant_id = request.participant_id;
        let actor_name = request.actor_name.clone();
        let mut original = room
            .social
            .history
            .iter()
            .find(|entry| {
                entry.message.message_id == *message_id && entry.message.recipient_id.is_none()
            })
            .map(|entry| (entry.message.clone(), entry.sender_authenticated));
        let persisted = room.persisted;
        let keeps_history = room
            .settings
            .as_ref()
            .is_some_and(|s| s.history_retention_days > 0);
        let pool = self.db_pool.clone();
        if original.is_none() && persisted && keeps_history {
            let pool = pool
                .as_ref()
                .ok_or_else(|| Refusal::Unavailable("Chat history unavailable".into()))?;
            let released = release(room);
            original = tokio::time::timeout(
                control::PERSISTENCE_TIMEOUT,
                super::history::lookup_public(pool, room_id.as_str(), message_id),
            )
            .await
            .map_err(|_| Refusal::TimedOut("Chat history timed out".into()))??;
            room = request.reacquire(released).await?;
        }
        let (original, authenticated) =
            original.ok_or_else(|| Refusal::NotFound("Message not found".into()))?;
        let removed_at = original.removed_at.unwrap_or_else(chrono::Utc::now);
        if original.removed_at.is_none() {
            let event = ModerationEvent::new(
                ModerationAction::MessageRemoved,
                Actor {
                    id: participant_id,
                    name: &actor_name,
                },
                Target {
                    id: original.participant_id.into(),
                    name: &original.participant_name,
                    authenticated,
                    ip: None,
                },
                Some(&format!("Message {message_id}")),
                None,
                None,
            );
            if persisted {
                let pool = pool
                    .as_ref()
                    .ok_or_else(|| Refusal::Unavailable("Moderation unavailable".into()))?;
                let released = release(room);
                request
                    .persist(self, &released, async {
                        let mut transaction = pool.begin().await?;
                        if keeps_history {
                            super::history::remove_public(
                                &mut transaction,
                                room_id.as_str(),
                                message_id,
                                removed_at,
                            )
                            .await?;
                        }
                        sqlx::query(DELETE_EPHEMERAL_ATTACHMENTS)
                            .bind(room_id)
                            .bind(message_id.as_uuid())
                            .execute(&mut *transaction)
                            .await?;
                        record_event(&mut transaction, room_id, &event, MAX_MODERATION_EVENTS)
                            .await?;
                        Ok(transaction.commit().await?)
                    })
                    .await?;
                room = request.reacquire(released).await?;
            } else {
                if let Some(pool) = &pool {
                    let released = release(room);
                    request
                        .persist(self, &released, async {
                            sqlx::query(DELETE_EPHEMERAL_ATTACHMENTS)
                                .bind(room_id)
                                .bind(message_id.as_uuid())
                                .execute(pool)
                                .await?;
                            Ok(())
                        })
                        .await?;
                    room = request.reacquire(released).await?;
                }
                room.social.record_moderation_event(event);
            }
        }
        room.social.remove_message(message_id, removed_at);
        room.broadcast_all(&ServerMessage::ChatMessageRemoved {
            message_id: *message_id,
            removed_at,
        });
        publish_pins(&room)?;
        Ok(SocialResponse::RemoveChatMessage {
            message_id: *message_id,
            removed_at,
        })
    }

    pub(super) async fn react_to_message<'a>(
        &self,
        request: &SocialRequest<'a>,
        mut room: HeldRoom<'a>,
        message_id: &MessageId,
        emoji: &str,
    ) -> Result<SocialResponse, RoomError> {
        let room_id = request.room_id;
        let participant_id = request.participant_id;
        let saved_public = room.persisted
            && room
                .settings
                .as_ref()
                .is_some_and(|settings| settings.history_retention_days > 0)
            && room
                .social
                .history
                .iter()
                .find(|entry| entry.message.message_id == *message_id)
                .is_none_or(|entry| entry.message.recipient_id.is_none());
        if saved_public {
            let ignored: Vec<_> = request
                .actor(&room)?
                .social
                .ignored
                .iter()
                .cloned()
                .collect();
            let pool = self
                .db_pool
                .as_ref()
                .ok_or_else(|| Refusal::Unavailable("History unavailable".into()))?;
            let released = release(room);
            let saved = request
                .persist(
                    self,
                    &released,
                    history::react_public(
                        pool,
                        room_id.as_str(),
                        message_id,
                        participant_id,
                        &ignored,
                        emoji,
                    ),
                )
                .await?;
            room = request.reacquire(released).await?;
            if let Some(message) = saved {
                publish_saved_reaction(&mut room, &message)?;
                return Ok(SocialResponse::ReactToMessage {
                    message_id: *message_id,
                    reactions: message.reactions.clone(),
                });
            }
        }
        let reactions = prepare_reaction(&room, participant_id, message_id, emoji)?;
        let private_message = room
            .social
            .history
            .iter()
            .find(|entry| entry.message.message_id == *message_id)
            .map(|entry| entry.message.clone());
        if !saved_public && let Some(pool) = &self.db_pool {
            let released = release(room);
            request
                .persist(
                    self,
                    &released,
                    history::save_reactions(pool, message_id, &reactions),
                )
                .await?;
            if let Some(message) = &private_message {
                self.account_updates().private_message(message);
            }
            room = request.reacquire(released).await?;
        }
        let reactions = publish_reaction(&mut room, message_id, reactions)?;
        Ok(SocialResponse::ReactToMessage {
            message_id: *message_id,
            reactions,
        })
    }
}
