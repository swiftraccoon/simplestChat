//! Sanctions and standing: camera and text sanctions, kicks, bans, roles and voice
//! requests, each committed through the room's control order.

use super::super::*;
use crate::limits::Budget;
use crate::room::publication::{RemovalPublication, SanctionPublication};

impl RoomManager {
    #[expect(
        clippy::too_many_arguments,
        reason = "moderation boundary keeps authorization identity and mutation fields explicit"
    )]
    pub(in crate::room) async fn update_punitive_state(
        &self,
        room_id: &RoomId,
        moderator_id: &ParticipantId,
        expected_sender: &mpsc::Sender<crate::OutboundJson>,
        target_participant_id: &ParticipantId,
        kind: moderation::PunitiveKind,
        enabled: bool,
        reason: Option<&str>,
    ) -> Result<bool, RoomError> {
        let moderator_id = *moderator_id;
        let expected_sender = expected_sender.clone();
        let target_participant_id = *target_participant_id;
        let reason = reason.map(String::from);
        self.run_room_control(room_id, move |manager, room_id, control| async move {
            manager
                .update_punitive_state_controlled(
                    &room_id,
                    &moderator_id,
                    &expected_sender,
                    &target_participant_id,
                    kind,
                    enabled,
                    reason.as_deref(),
                    control,
                )
                .await
        })
        .await
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "owned moderation keeps authorized identities, sanction fields and control \
            guard explicit"
    )]
    pub(in crate::room) async fn update_punitive_state_controlled(
        &self,
        room_id: &RoomId,
        moderator_id: &ParticipantId,
        expected_sender: &mpsc::Sender<crate::OutboundJson>,
        target_participant_id: &ParticipantId,
        kind: moderation::PunitiveKind,
        enabled: bool,
        reason: Option<&str>,
        control: control::RoomControl,
    ) -> Result<bool, RoomError> {
        if reason.is_some_and(|value| !moderation::valid_reason(value)) {
            return Err(Refusal::Invalid(
                "Moderation reason must be at most 256 bytes without control characters".into(),
            )
            .into());
        }

        let room_lock = self.get_room(room_id)?;
        let mut room = room_lock.write().await;
        let (
            moderator_role,
            moderator_authenticated,
            moderator_name,
            target_authenticated,
            target_ip,
            target_name,
        ) = {
            let moderator = Self::participant_for_sender(&room, moderator_id, expected_sender)?;
            let target = room
                .participants
                .get(target_participant_id)
                .ok_or_else(|| Refusal::NotFound("Target participant not found".into()))?;
            (
                moderator.role,
                moderator.authenticated,
                moderator.name.clone(),
                target.authenticated,
                target.ip,
                target.name.clone(),
            )
        };
        let target_participant_ids =
            moderation_cohort(&room, target_participant_id, moderator_role)?;
        let target_lobby_ids =
            guest_ip_lobby_cohort(&room, target_authenticated, target_ip, moderator_role)?;
        let sanction_key =
            SanctionKey::for_identity(target_participant_id, target_authenticated, target_ip);
        if punitive_cohort_matches(
            &room,
            &target_participant_ids,
            &target_lobby_ids,
            &sanction_key,
            kind,
            enabled,
        ) {
            return Ok(false);
        }
        if !room.admin_mutations.reserve(std::time::Instant::now()) {
            return Err(Refusal::RateLimited(
                "Room administration changes are rate limited".into(),
            )
            .into());
        }
        let event = moderation::ModerationEvent::new(
            moderation::ModerationAction::for_punitive(kind, enabled),
            moderation::Actor {
                id: moderator_id,
                name: &moderator_name,
            },
            moderation::Target {
                id: target_participant_id.into(),
                name: &target_name,
                authenticated: target_authenticated,
                ip: target_ip,
            },
            reason,
            None,
            None,
        );

        let persisted = room.persisted;
        drop(room);
        if persisted {
            let pool = self.db_pool.as_ref().ok_or_else(|| {
                Refusal::Unavailable("Moderation service is temporarily unavailable".into())
            })?;
            let applied_by = moderator_authenticated
                .then(|| moderator_id.as_uuid())
                .ok_or_else(|| Refusal::Forbidden("A registered moderator is required".into()))?;
            let sanction = moderation::Sanction {
                identity: moderation::SanctionIdentity::of(
                    target_participant_id,
                    target_authenticated,
                    target_ip,
                )?,
                reason,
                applied_by,
            };
            self.persist_room(
                room_id,
                &room_lock,
                moderation::set_punitive_state(pool, room_id, sanction, kind, enabled, &event),
            )
            .await
            .map_err(|error| control::Save::Sanction.failure(room_id, error))?;
        }

        let mut room = room_lock.write().await;
        room.ensure_live()?;
        if !persisted {
            room.social.record_moderation_event(event);
        }
        let revoked = room.publish_sanction(&SanctionPublication {
            target: *target_participant_id,
            participants: target_participant_ids,
            lobby: target_lobby_ids,
            authenticated: target_authenticated,
            ip: target_ip,
            kind,
            enabled,
        });
        let active_observer = room.active_speaker_observer.clone();
        let audio_observer = room.audio_level_observer.clone();
        drop(room);

        control.release();
        self.close_revoked_producers(room_id, revoked, active_observer, audio_observer)
            .await;
        Ok(true)
    }

    /// Force-close all video/screen producers for a target participant
    pub(crate) async fn close_cam(
        &self,
        room_id: &RoomId,
        moderator_id: &ParticipantId,
        expected_sender: &mpsc::Sender<crate::OutboundJson>,
        target_participant_id: &ParticipantId,
    ) -> Result<(), RoomError> {
        // Collect producer IDs to close (under room lock)
        let (producers_to_close, target_media_session_id): (Vec<ProducerId>, uuid::Uuid) = {
            let room_lock = self.get_room(room_id)?;
            let _control = control::lock_room(&room_lock).await;
            let mut room = room_lock.write().await;

            let moderator = Self::participant_for_sender(&room, moderator_id, expected_sender)?;
            let target = room
                .participants
                .get(target_participant_id)
                .ok_or_else(|| Refusal::NotFound("Target participant not found".into()))?;

            if !moderator.role.can_moderate(target.role) {
                return Err(Refusal::Forbidden(
                    "Insufficient permissions to moderate this participant".into(),
                )
                .into());
            }

            // Collect video producers (camera and screen). An authorized retry
            // against an already-closed camera is a successful no-op.
            let producers: Vec<ProducerId> = target
                .producers
                .iter()
                .filter(|(_, record)| record.kind == MediaKind::Video)
                .map(|(id, _)| *id)
                .collect();
            let target_media_session_id = target.media_session_id;
            if producers.is_empty() {
                return Ok(());
            }
            if !room.admin_mutations.reserve(std::time::Instant::now()) {
                return Err(Refusal::RateLimited(
                    "Room administration changes are rate limited".into(),
                )
                .into());
            }
            (producers, target_media_session_id)
        };

        // Close producers outside room lock (async mediasoup IPC)
        let media_participant_id =
            Self::media_participant_id(room_id, target_participant_id, target_media_session_id);
        for producer_id in &producers_to_close {
            if let Err(e) = self
                .media_server
                .transport_manager()
                .close_producer(&media_participant_id, *producer_id)
                .await
            {
                warn!(
                    "Failed to close producer {} for close_cam: {}",
                    producer_id, e
                );
            }
        }

        // Remove from room tracking and broadcast
        {
            let room_lock = self.get_room(room_id)?;
            let mut room = room_lock.write().await;
            room.ensure_live()?;
            if let Some(target) = room
                .participants
                .get_mut(target_participant_id)
                .filter(|target| target.media_session_id == target_media_session_id)
            {
                for pid in &producers_to_close {
                    target.producers.remove(pid);
                }
                for pid in &producers_to_close {
                    room.producer_to_participant.remove(pid);
                    room.broadcast_all(&ServerMessage::ForceClosedProducer {
                        producer_id: *pid,
                        reason: "Closed by moderator".to_string(),
                    });
                    room.broadcast_all(&ServerMessage::ProducerClosed { producer_id: *pid });
                }
            }
        }

        info!(
            "close_cam: {} closed {} video producers for {} in room {}",
            moderator_id,
            producers_to_close.len(),
            target_participant_id,
            room_id.log_handle()
        );
        Ok(())
    }

    /// Ban a participant from producing video/screen (close existing + prevent future)
    pub(crate) async fn cam_ban(
        &self,
        room_id: &RoomId,
        moderator_id: &ParticipantId,
        expected_sender: &mpsc::Sender<crate::OutboundJson>,
        target_participant_id: &ParticipantId,
        reason: Option<&str>,
    ) -> Result<(), RoomError> {
        let changed = self
            .update_punitive_state(
                room_id,
                moderator_id,
                expected_sender,
                target_participant_id,
                moderation::PunitiveKind::CamBanned,
                true,
                reason,
            )
            .await?;

        if changed {
            info!(
                "cam_ban: {} cam-banned {} in room {}",
                moderator_id,
                target_participant_id,
                room_id.log_handle()
            );
        }
        Ok(())
    }

    /// Remove cam ban from a participant
    pub(crate) async fn cam_unban(
        &self,
        room_id: &RoomId,
        moderator_id: &ParticipantId,
        expected_sender: &mpsc::Sender<crate::OutboundJson>,
        target_participant_id: &ParticipantId,
    ) -> Result<(), RoomError> {
        let changed = self
            .update_punitive_state(
                room_id,
                moderator_id,
                expected_sender,
                target_participant_id,
                moderation::PunitiveKind::CamBanned,
                false,
                None,
            )
            .await?;

        if changed {
            info!(
                "cam_unban: {} cam-unbanned {} in room {}",
                moderator_id,
                target_participant_id,
                room_id.log_handle()
            );
        }
        Ok(())
    }

    /// Mute a participant's text chat
    pub(crate) async fn text_mute(
        &self,
        room_id: &RoomId,
        moderator_id: &ParticipantId,
        expected_sender: &mpsc::Sender<crate::OutboundJson>,
        target_participant_id: &ParticipantId,
    ) -> Result<(), RoomError> {
        let changed = self
            .update_punitive_state(
                room_id,
                moderator_id,
                expected_sender,
                target_participant_id,
                moderation::PunitiveKind::Muted,
                true,
                None,
            )
            .await?;

        if changed {
            info!(
                "text_mute: {} text-muted {} in room {}",
                moderator_id,
                target_participant_id,
                room_id.log_handle()
            );
        }
        Ok(())
    }

    /// Unmute a participant's text chat
    pub(crate) async fn text_unmute(
        &self,
        room_id: &RoomId,
        moderator_id: &ParticipantId,
        expected_sender: &mpsc::Sender<crate::OutboundJson>,
        target_participant_id: &ParticipantId,
    ) -> Result<(), RoomError> {
        let changed = self
            .update_punitive_state(
                room_id,
                moderator_id,
                expected_sender,
                target_participant_id,
                moderation::PunitiveKind::Muted,
                false,
                None,
            )
            .await?;

        if changed {
            info!(
                "text_unmute: {} text-unmuted {} in room {}",
                moderator_id,
                target_participant_id,
                room_id.log_handle()
            );
        }
        Ok(())
    }

    /// Kick a participant from the room
    pub(crate) async fn kick_participant(
        &self,
        room_id: &RoomId,
        moderator_id: &ParticipantId,
        expected_sender: &mpsc::Sender<crate::OutboundJson>,
        target_participant_id: &ParticipantId,
        reason: Option<&str>,
        report_id: Option<uuid::Uuid>,
    ) -> Result<(), RoomError> {
        // Check permissions and remove under room lock
        let target_media_session_id = {
            let room_lock = self.get_room(room_id)?;
            let _control = control::lock_room(&room_lock).await;
            let mut room = room_lock.write().await;

            let moderator = Self::participant_for_sender(&room, moderator_id, expected_sender)?;
            let target = room
                .participants
                .get(target_participant_id)
                .ok_or_else(|| Refusal::NotFound("Target participant not found".into()))?;

            if !moderator.role.can_moderate(target.role) {
                return Err(Refusal::Forbidden(
                    "Insufficient permissions to kick this participant".into(),
                )
                .into());
            }
            let (target_authenticated, target_ip, target_name) =
                (target.authenticated, target.ip, target.name.clone());
            let event = moderation::ModerationEvent::new(
                moderation::ModerationAction::Kick,
                moderation::Actor {
                    id: moderator_id,
                    name: &moderator.name,
                },
                moderation::Target {
                    id: target_participant_id.into(),
                    name: &target.name,
                    authenticated: target.authenticated,
                    ip: target.ip,
                },
                reason,
                None,
                report_id,
            );
            if !room.admin_mutations.reserve(std::time::Instant::now()) {
                return Err(Refusal::RateLimited(
                    "Room administration changes are rate limited".into(),
                )
                .into());
            }
            // A kick leaves no sanction row, so its history entry (and the
            // report it answers) is written first; the target may leave in the
            // meantime, in which case the entry stands and the kick is moot.
            if room.persisted {
                let pool = self.db_pool.as_ref().ok_or_else(|| {
                    Refusal::Unavailable("Moderation service is temporarily unavailable".into())
                })?;
                drop(room);
                self.persist_room(
                    room_id,
                    &room_lock,
                    moderation::persist_event(pool, room_id, &event),
                )
                .await
                .map_err(|error| control::Save::Kick.failure(room_id, error))?;
                room = room_lock.write().await;
                room.ensure_live()?;
                if !room.participants.contains_key(target_participant_id) {
                    return Err(Refusal::NotFound("Target participant not found".into()).into());
                }
            } else {
                if let Some(report_id) = report_id {
                    room.social.link_report(&report_id.to_string())?;
                }
                room.social.record_moderation_event(event);
            }

            room.publish_removal(RemovalPublication {
                ban: false,
                participants: vec![*target_participant_id],
                lobby: Vec::new(),
                authenticated: target_authenticated,
                ip: target_ip,
                name: target_name,
                reason: reason.map(String::from),
                duration_seconds: None,
            })
            .into_iter()
            .next()
            .map(|session| session.media_session_id)
            // The target was checked under this same room lock, so the
            // removal names its session; refuse rather than assume it.
            .ok_or_else(|| Refusal::NotFound("Target participant not found".into()))?
        };

        // Clean up media outside lock
        let media_participant_id =
            Self::media_participant_id(room_id, target_participant_id, target_media_session_id);
        if let Err(e) = self
            .media_server
            .transport_manager()
            .remove_participant(&media_participant_id)
            .await
        {
            warn!(
                "Failed to clean up media for kicked participant {}: {}",
                target_participant_id, e
            );
        }

        info!(
            "kick: {} kicked {} from room {}",
            moderator_id,
            target_participant_id,
            room_id.log_handle()
        );
        Ok(())
    }

    /// Ban a participant from the room (kick + durable state for persisted rooms)
    #[expect(
        clippy::too_many_arguments,
        reason = "a ban names its room, actor, socket, target, reason, duration and the report \
            it answers"
    )]
    pub(crate) async fn ban_participant(
        &self,
        room_id: &RoomId,
        moderator_id: &ParticipantId,
        expected_sender: &mpsc::Sender<crate::OutboundJson>,
        target_participant_id: &ParticipantId,
        reason: Option<&str>,
        duration: Option<u64>,
        report_id: Option<uuid::Uuid>,
    ) -> Result<(), RoomError> {
        let moderator_id = *moderator_id;
        let expected_sender = expected_sender.clone();
        let target_participant_id = *target_participant_id;
        let reason = reason.map(String::from);
        self.run_room_control(room_id, move |manager, room_id, control| async move {
            manager
                .ban_participant_controlled(
                    &room_id,
                    &moderator_id,
                    &expected_sender,
                    &target_participant_id,
                    reason.as_deref(),
                    duration,
                    report_id,
                    control,
                )
                .await
        })
        .await
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "owned ban retains the authorized actor, target, duration and control guard"
    )]
    pub(in crate::room) async fn ban_participant_controlled(
        &self,
        room_id: &RoomId,
        moderator_id: &ParticipantId,
        expected_sender: &mpsc::Sender<crate::OutboundJson>,
        target_participant_id: &ParticipantId,
        reason: Option<&str>,
        duration: Option<u64>,
        report_id: Option<uuid::Uuid>,
        control: control::RoomControl,
    ) -> Result<(), RoomError> {
        const MAX_BAN_DURATION_SECS: u64 = 10 * 365 * 24 * 60 * 60;
        if duration.is_some_and(|seconds| seconds == 0 || seconds > MAX_BAN_DURATION_SECS) {
            return Err(Refusal::Invalid(
                "Ban duration must be between 1 second and 10 years".into(),
            )
            .into());
        }
        if reason.is_some_and(|value| !moderation::valid_reason(value)) {
            return Err(Refusal::Invalid(
                "Ban reason must be at most 256 bytes without control characters".into(),
            )
            .into());
        }
        // The control guard pins authority and membership across unlocked SQL.
        // An unauthenticated target with an IP represents the entire live guest
        // cohort on that IP, matching the durable/in-memory ban key.
        let target_sessions = {
            let room_lock = self.get_room(room_id)?;
            let mut room = room_lock.write().await;

            let moderator = Self::participant_for_sender(&room, moderator_id, expected_sender)?;
            let target = room
                .participants
                .get(target_participant_id)
                .ok_or_else(|| Refusal::NotFound("Target participant not found".into()))?;

            let target_participant_ids =
                moderation_cohort(&room, target_participant_id, moderator.role)?;
            let moderator_authenticated = moderator.authenticated;
            let moderator_name = moderator.name.clone();
            let target_authenticated = target.authenticated;
            let target_ip = target.ip;
            let target_name = target.name.clone();
            let target_lobby_ids =
                guest_ip_lobby_cohort(&room, target_authenticated, target_ip, moderator.role)?;
            room.social.reserve_ban()?;
            if !room.admin_mutations.reserve(std::time::Instant::now()) {
                return Err(Refusal::RateLimited(
                    "Room administration changes are rate limited".into(),
                )
                .into());
            }
            let expires_at = duration.and_then(|seconds| {
                chrono::Utc::now().checked_add_signed(chrono::Duration::seconds(seconds as i64))
            });
            let event = moderation::ModerationEvent::new(
                moderation::ModerationAction::Ban,
                moderation::Actor {
                    id: moderator_id,
                    name: &moderator_name,
                },
                moderation::Target {
                    id: target_participant_id.into(),
                    name: &target_name,
                    authenticated: target_authenticated,
                    ip: target_ip,
                },
                reason,
                expires_at,
                report_id,
            );

            // Persist first so a successful response never represents only a
            // transient ban that disappears when the runtime room is removed.
            let persisted = room.persisted;
            drop(room);
            if persisted {
                let pool = self.db_pool.as_ref().ok_or_else(|| {
                    Refusal::Unavailable("Ban service is temporarily unavailable".into())
                })?;
                let applied_by = moderator_authenticated
                    .then(|| moderator_id.as_uuid())
                    .ok_or_else(|| {
                        Refusal::Forbidden("A registered moderator is required".into())
                    })?;
                let sanction = moderation::Sanction {
                    identity: moderation::SanctionIdentity::of(
                        target_participant_id,
                        target_authenticated,
                        target_ip,
                    )?,
                    reason,
                    applied_by,
                };
                self.persist_room(
                    room_id,
                    &room_lock,
                    moderation::persist_ban(pool, room_id, sanction, expires_at, &event),
                )
                .await
                .map_err(|error| control::Save::Ban.failure(room_id, error))?;
            }

            let mut room = room_lock.write().await;
            room.ensure_live()?;
            if !persisted {
                if let Some(report_id) = report_id {
                    room.social.link_report(&report_id.to_string())?;
                }
                room.social.record_moderation_event(event);
            }
            room.publish_removal(RemovalPublication {
                ban: true,
                participants: target_participant_ids,
                lobby: target_lobby_ids,
                authenticated: target_authenticated,
                ip: target_ip,
                name: target_name,
                reason: reason.map(String::from),
                duration_seconds: duration,
            })
        };
        control.release();

        // Clean up media outside lock
        for session in target_sessions {
            let media_participant_id = Self::media_participant_id(
                room_id,
                &session.participant_id,
                session.media_session_id,
            );
            if let Err(e) = self
                .media_server
                .transport_manager()
                .remove_participant(&media_participant_id)
                .await
            {
                warn!(
                    "Failed to clean up media for banned participant {}: {}",
                    session.participant_id, e
                );
            }
        }

        info!(
            "ban: {} banned {} from room {}",
            moderator_id,
            target_participant_id,
            room_id.log_handle()
        );
        Ok(())
    }

    /// Remove a participant from the room's ban list
    pub(crate) async fn unban_participant(
        &self,
        room_id: &RoomId,
        moderator_id: &ParticipantId,
        expected_sender: &mpsc::Sender<crate::OutboundJson>,
        target_user_id: &UserId,
    ) -> Result<(), RoomError> {
        let moderator_id = *moderator_id;
        let expected_sender = expected_sender.clone();
        let target_user_id = *target_user_id;
        self.run_room_control(room_id, move |manager, room_id, control| async move {
            manager
                .unban_participant_controlled(
                    &room_id,
                    &moderator_id,
                    &expected_sender,
                    &target_user_id,
                    control,
                )
                .await
        })
        .await
    }

    pub(in crate::room) async fn unban_participant_controlled(
        &self,
        room_id: &RoomId,
        moderator_id: &ParticipantId,
        expected_sender: &mpsc::Sender<crate::OutboundJson>,
        target_user_id: &UserId,
        control: control::RoomControl,
    ) -> Result<(), RoomError> {
        let target_participant_id = &ParticipantId::from(target_user_id.as_uuid());
        let room_lock = self.get_room(room_id)?;
        let mut room = room_lock.write().await;
        room.ensure_live()?;

        let moderator = Self::participant_for_sender(&room, moderator_id, expected_sender)?;

        if moderator.role < roles::Role::Admin {
            return Err(Refusal::Forbidden(
                "Insufficient permissions to unban (requires Admin+)".into(),
            )
            .into());
        }
        let moderator_name = moderator.name.clone();

        room.prune_expired_bans(std::time::Instant::now());
        if room
            .banned_guest_participants
            .contains(target_participant_id)
        {
            return Err(Refusal::Invalid(
                "Guest bans are identity/IP-scoped and cannot be removed by participant ID".into(),
            )
            .into());
        }

        let in_memory_exists = room.banned_participants.contains_key(target_participant_id);
        let persisted_target = room.persisted.then(|| target_participant_id.as_uuid());
        if !in_memory_exists && persisted_target.is_none() {
            return Err(Refusal::NotFound("Participant is not banned".into()).into());
        }
        if !room.admin_mutations.reserve(std::time::Instant::now()) {
            return Err(Refusal::RateLimited(
                "Room administration changes are rate limited".into(),
            )
            .into());
        }

        // Also clear any persisted user ban (target id == user uuid for
        // registered users; guests have no stable identity to unban). Keep the
        // control guard through this write so deletion/recreation cannot
        // redirect a delayed unban into a replacement room. Readers remain free.
        drop(room);
        let mut persisted_removed = false;
        if let Some(uid) = persisted_target {
            let pool = self.db_pool.as_ref().ok_or_else(|| {
                Refusal::Unavailable("Ban service is temporarily unavailable".into())
            })?;
            persisted_removed = self
                .persist_room(
                    room_id,
                    &room_lock,
                    moderation::remove_user_ban(
                        pool,
                        room_id,
                        uid,
                        moderation::Actor {
                            id: moderator_id,
                            name: &moderator_name,
                        },
                    ),
                )
                .await
                .map_err(|error| control::Save::Unban.failure(room_id, error))?;
        }

        let mut room = room_lock.write().await;
        room.ensure_live()?;
        let in_memory = room
            .banned_participants
            .remove(target_participant_id)
            .is_some();

        if !in_memory && !persisted_removed {
            return Err(Refusal::NotFound("Participant is not banned".into()).into());
        }
        let banned_name = room.social.forget_user_ban(target_participant_id);
        if !room.persisted {
            room.social
                .record_moderation_event(moderation::ModerationEvent::new(
                    moderation::ModerationAction::Unban,
                    moderation::Actor {
                        id: moderator_id,
                        name: &moderator_name,
                    },
                    moderation::Target {
                        id: target_participant_id.into(),
                        name: banned_name.as_deref().unwrap_or("Removed account"),
                        authenticated: true,
                        ip: None,
                    },
                    None,
                    None,
                    None,
                ));
        }
        drop(room);
        control.release();

        info!(
            "unban: {} unbanned {} from room {}",
            moderator_id,
            target_participant_id,
            room_id.log_handle()
        );
        Ok(())
    }

    /// Set a participant's role
    pub(crate) async fn set_participant_role(
        &self,
        room_id: &RoomId,
        setter_id: &ParticipantId,
        expected_sender: &mpsc::Sender<crate::OutboundJson>,
        target_participant_id: &ParticipantId,
        new_role: roles::Role,
    ) -> Result<(), RoomError> {
        let setter_id = *setter_id;
        let expected_sender = expected_sender.clone();
        let target_participant_id = *target_participant_id;
        self.run_room_control(room_id, move |manager, room_id, control| async move {
            manager
                .set_participant_role_controlled(
                    &room_id,
                    &setter_id,
                    &expected_sender,
                    &target_participant_id,
                    new_role,
                    control,
                )
                .await
        })
        .await
    }

    pub(in crate::room) async fn set_participant_role_controlled(
        &self,
        room_id: &RoomId,
        setter_id: &ParticipantId,
        expected_sender: &mpsc::Sender<crate::OutboundJson>,
        target_participant_id: &ParticipantId,
        new_role: roles::Role,
        control: control::RoomControl,
    ) -> Result<(), RoomError> {
        let room_lock = self.get_room(room_id)?;
        let mut room = room_lock.write().await;

        let setter = Self::participant_for_sender(&room, setter_id, expected_sender)?;
        let target = room
            .participants
            .get(target_participant_id)
            .ok_or_else(|| Refusal::NotFound("Target participant not found".into()))?;

        if !setter.role.can_set_role(target.role, new_role) {
            return Err(
                Refusal::Forbidden("Insufficient permissions to set this role".into()).into(),
            );
        }
        if target.authenticated && new_role == roles::Role::Guest {
            return Err(Refusal::Forbidden(
                "Registered participants must be assigned at least the user role".into(),
            )
            .into());
        }
        if target.role == new_role {
            return Ok(());
        }

        let setter_authenticated = setter.authenticated;
        let target_authenticated = target.authenticated;
        if !room.admin_mutations.reserve(std::time::Instant::now()) {
            return Err(Refusal::RateLimited(
                "Room administration changes are rate limited".into(),
            )
            .into());
        }

        let persisted = room.persisted;
        drop(room);
        if persisted {
            if !setter_authenticated || !target_authenticated {
                return Err(Refusal::Forbidden(
                    "Persistent roles require registered participants".into(),
                )
                .into());
            }
            let granted_by = setter_id.as_uuid();
            let target_user = target_participant_id.as_uuid();
            let pool = self.db_pool.as_ref().ok_or_else(|| {
                Refusal::Unavailable("Role service is temporarily unavailable".into())
            })?;
            self.persist_room(
                room_id,
                &room_lock,
                roles::set_role(pool, room_id, &target_user, new_role, &granted_by),
            )
            .await
            .map_err(|error| control::Save::Role.failure(room_id, error))?;
        }

        let mut room = room_lock.write().await;
        room.ensure_live()?;
        let revoked = room.publish_role(target_participant_id, new_role, *setter_id);
        let active_observer = room.active_speaker_observer.clone();
        let audio_observer = room.audio_level_observer.clone();
        drop(room);
        control.release();

        self.close_revoked_producers(room_id, revoked, active_observer, audio_observer)
            .await;

        info!(
            "set_role: {} set {} to {:?} in room {}",
            setter_id,
            target_participant_id,
            new_role,
            room_id.log_handle()
        );
        Ok(())
    }

    /// Request voice in a moderated room (broadcasts to Moderator+ participants)
    pub(crate) async fn request_voice(
        &self,
        room_id: &RoomId,
        participant_id: &ParticipantId,
        expected_sender: &mpsc::Sender<crate::OutboundJson>,
    ) -> Result<(), RoomError> {
        let room_lock = self.get_room(room_id)?;
        let mut room = room_lock.write().await;

        let participant = Self::participant_for_sender(&room, participant_id, expected_sender)?;

        let display_name = participant.name.clone();

        if !room.voice_requests.reserve(std::time::Instant::now()) {
            return Err(
                Refusal::RateLimited("Room voice-request rate limit exceeded".into()).into(),
            );
        }

        room.broadcast_to_role(
            roles::Role::Moderator,
            &ServerMessage::VoiceRequested {
                participant_id: *participant_id,
                display_name,
            },
        );

        info!(
            "request_voice: {} requested voice in room {}",
            participant_id,
            room_id.log_handle()
        );
        Ok(())
    }
}
