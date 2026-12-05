//! Account-authorized administration of saved rooms without joining a call.
//!
//! Creation, runtime control and database authorization have one order. An
//! admitted mutation owns its commit and publication even when HTTP disconnects.
use super::publication::{RemovalPublication, SanctionPublication};
use super::settings::{RoomSettingsView, SettingsPatch};
use super::{IdentityUpdateGuard, Room, RoomManager, api, control, moderation, roles, settings};
use crate::auth::{
    account, sessions,
    types::{AuthError, Principal},
};
use crate::ids::{ParticipantId, RoomId, UserId};
use crate::limits::Budget;
use crate::room::refusal::{Refusal, RoomError};
use crate::signaling::{
    SignalingServer,
    protocol::{
        BansPage, HistoryPage, LobbyEntry, LobbyPage, MemberEntry, MembersPage,
        ModerationEventView, ReportsPage, ServerMessage,
    },
};
use axum::{
    Json,
    extract::{Path, Query, State},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::IntoResponse,
};
use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde_json::{Value, json};
use sqlx::{PgConnection, Postgres, Transaction};
use std::{net::IpAddr, sync::Arc};
use tokio::sync::{OwnedMutexGuard, RwLock};
use uuid::Uuid;

const PAGE_SIZE: usize = 100;
const MAX_OFFSET: u32 = 10_000;

impl SettingsPatch {
    fn apply(&self, current: &settings::RoomSettings) -> Result<settings::RoomSettings, RoomError> {
        for (value, maximum) in [
            (self.max_participants, 10_000),
            (self.max_broadcasters, 1_000),
        ] {
            if value
                .flatten()
                .is_some_and(|value| !(1..=maximum).contains(&value))
            {
                return Err(Refusal::Invalid(
                    "Room limits must be positive and within server bounds".into(),
                )
                .into());
            }
        }
        if self
            .password
            .as_ref()
            .and_then(Option::as_ref)
            .is_some_and(|value| !settings::valid_new_room_password(value.expose_secret()))
        {
            return Err(Refusal::Invalid(
                "Room password must be 8–256 bytes without control characters".into(),
            )
            .into());
        }
        let mut updated = current.clone();
        settings::apply_settings_update(&mut updated, self);
        if updated
            .max_broadcasters
            .zip(updated.max_participants)
            .is_some_and(|(broadcasters, participants)| broadcasters > participants)
        {
            return Err(Refusal::Invalid(
                "Maximum broadcasters cannot exceed maximum participants".into(),
            )
            .into());
        }
        Ok(updated)
    }
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PageQuery {
    pub offset: Option<u32>,
}

impl PageQuery {
    fn offset(&self) -> Result<i64, RoomError> {
        let value = self.offset.unwrap_or(0);
        if value > MAX_OFFSET {
            return Err(Refusal::Invalid("Invalid administration page".into()).into());
        }
        Ok(i64::from(value))
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RoleRequest {
    pub role: roles::Role,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ReportRequest {
    pub status: moderation::ReportResolution,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct LobbyRequest {
    pub action: moderation::LobbyAction,
    pub reason: Option<String>,
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct SanctionRequest {
    pub target_participant_id: ParticipantId,
    pub kind: moderation::SanctionKind,
    pub enabled: bool,
    pub reason: Option<String>,
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct ModerationRequest {
    pub action: moderation::ModerationCommand,
    pub target_participant_id: ParticipantId,
    pub reason: Option<String>,
    pub duration_seconds: Option<u64>,
    pub report_id: Option<Uuid>,
}

impl ModerationRequest {
    fn validate(&self) -> Result<(), RoomError> {
        let duration_allowed = match self.action {
            moderation::ModerationCommand::Kick => self.duration_seconds.is_none(),
            moderation::ModerationCommand::Ban => self
                .duration_seconds
                .is_none_or(|seconds| (1..=10 * 365 * 24 * 3600).contains(&seconds)),
        };
        if !duration_allowed {
            return Err(Refusal::Invalid(
                "Ban duration must be between 1 second and 10 years".into(),
            )
            .into());
        }
        if self
            .reason
            .as_ref()
            .is_some_and(|reason| !moderation::valid_reason(reason))
        {
            return Err(Refusal::Invalid(
                "Moderation reason must be at most 256 bytes without control characters".into(),
            )
            .into());
        }
        Ok(())
    }
}

enum Command {
    Settings(SettingsPatch),
    Role(Uuid, roles::Role),
    Unban(Uuid),
    Report(Uuid, moderation::ReportResolution),
    Moderate(ModerationRequest),
    Lobby(ParticipantId, LobbyRequest),
    Sanction(SanctionRequest),
}

enum Publication {
    Settings(settings::RoomSettings, Option<Option<String>>),
    Role(Uuid, roles::Role),
    Unban(Option<Uuid>, Option<IpAddr>),
    Moderate(RemovalPublication),
    Sanction(SanctionPublication),
    None,
}

struct Context {
    manager: RoomManager,
    room_id: RoomId,
    user: Uuid,
    session: Uuid,
    /// When the access token that admitted this change stops being accepted.
    expires_at: DateTime<Utc>,
    session_expires_at: DateTime<Utc>,
    actor_name: String,
    role: roles::Role,
    settings: settings::RoomSettings,
    runtime: Option<Arc<RwLock<Room>>>,
    transaction: Option<Transaction<'static, Postgres>>,
    _identity: IdentityUpdateGuard,
    _control: Option<OwnedMutexGuard<()>>,
}

fn response_error(status: StatusCode, message: &'static str) -> api::RoomApiError {
    (status, private_headers(), Json(json!({"error": message})))
        .into_response()
        .into()
}

fn database_error(error: impl Into<RoomError>) -> api::RoomApiError {
    match error.into() {
        RoomError::Refused(refusal) => (
            refusal.status(),
            private_headers(),
            Json(json!({"error": refusal.message()})),
        )
            .into_response()
            .into(),
        RoomError::Database(sqlx::Error::RowNotFound) => {
            response_error(StatusCode::NOT_FOUND, "Room or record not found")
        }
        RoomError::Database(error) => {
            crate::db::record_error(&error);
            // PostgreSQL details can include the failed room row, including
            // its password hash. The aggregate error category is sufficient.
            tracing::warn!("Saved room administration failed");
            response_error(
                StatusCode::SERVICE_UNAVAILABLE,
                "Room administration is unavailable; reload before retrying a change",
            )
        }
        error => {
            tracing::warn!(%error, "Saved room administration failed inside the server");
            database_error(error.into_refusal())
        }
    }
}

fn private_headers() -> HeaderMap {
    let mut headers = HeaderMap::new();
    headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, no-store"),
    );
    headers
}

/// The refusal for database work on an admission whose transaction has already
/// been committed. Every path commits last, so nothing reaches it; were
/// something to, the request would end with this definite refusal, which never
/// quarantines the room, instead of a panic.
fn settled() -> RoomError {
    Refusal::Unavailable(
        "Room administration is unavailable; reload before retrying a change".into(),
    )
    .into()
}

impl Context {
    async fn admit(
        manager: RoomManager,
        room_id: RoomId,
        principal: Principal,
    ) -> Result<Self, api::RoomApiError> {
        let creation = tokio::time::timeout(
            control::ADMISSION_TIMEOUT,
            manager.room_creation_lock.clone().lock_owned(),
        )
        .await
        .map_err(|_| {
            response_error(
                StatusCode::SERVICE_UNAVAILABLE,
                "Room creation is busy; try again",
            )
        })?;
        if manager.drain.is_draining() || manager.deleting_rooms.read().contains_key(&room_id) {
            return Err(response_error(
                StatusCode::SERVICE_UNAVAILABLE,
                "Room is unavailable",
            ));
        }
        if manager.identity_updates.read().contains(&room_id) {
            return Err(response_error(
                StatusCode::SERVICE_UNAVAILABLE,
                "Room administration is busy; try again",
            ));
        }
        let identity = manager.begin_identity_update(&room_id);
        let runtime = manager.rooms.read().get(&room_id).cloned();
        drop(creation);
        let control = if let Some(runtime) = runtime.as_ref() {
            let guard =
                tokio::time::timeout(control::ADMISSION_TIMEOUT, control::lock_room(runtime))
                    .await
                    .map_err(|_| {
                        response_error(
                            StatusCode::SERVICE_UNAVAILABLE,
                            "Room control is busy; try again",
                        )
                    })?;
            let room = runtime.read().await;
            if room.deleting || !room.persisted {
                return Err(response_error(
                    StatusCode::NOT_FOUND,
                    "Saved room not found",
                ));
            }
            Some(guard)
        } else {
            None
        };
        let pool = manager
            .db_pool
            .as_ref()
            .ok_or_else(|| AuthError::NotConfigured.into_response())?;
        let database = async {
            let mut transaction = pool.begin().await.map_err(database_error)?;
            sqlx::query("SET LOCAL statement_timeout='5s'")
                .execute(&mut *transaction)
                .await
                .map_err(database_error)?;
            sqlx::query("SET LOCAL lock_timeout='5s'")
                .execute(&mut *transaction)
                .await
                .map_err(database_error)?;
            if Utc::now() >= principal.expires_at {
                return Err(AuthError::TokenExpired.into_response().into());
            }
            let (user, _) = sessions::lock_current_session(&mut transaction, &principal)
                .await
                .map_err(IntoResponse::into_response)?;
            let owner: Uuid =
                sqlx::query_scalar("SELECT owner_id FROM rooms WHERE id=$1 FOR UPDATE")
                    .bind(&room_id)
                    .fetch_optional(&mut *transaction)
                    .await
                    .map_err(database_error)?
                    .ok_or_else(|| response_error(StatusCode::NOT_FOUND, "Saved room not found"))?;
            let membership: Option<roles::Role> = sqlx::query_scalar(
                "SELECT role FROM room_roles WHERE room_id=$1 AND user_id=$2 FOR UPDATE",
            )
            .bind(&room_id)
            .bind(user)
            .fetch_optional(&mut *transaction)
            .await
            .map_err(database_error)?;
            let role = if owner == user {
                roles::Role::Owner
            } else {
                membership.unwrap_or(roles::Role::User)
            };
            if role < roles::Role::Moderator {
                return Err(response_error(
                    StatusCode::FORBIDDEN,
                    "Insufficient room permissions",
                ));
            }
            let actor_name: String =
                sqlx::query_scalar("SELECT display_name FROM users WHERE id=$1")
                    .bind(user)
                    .fetch_one(&mut *transaction)
                    .await
                    .map_err(database_error)?;
            let (settings, _) = settings::load_room(&mut *transaction, &room_id)
                .await
                .map_err(database_error)?
                .ok_or_else(|| database_error(sqlx::Error::RowNotFound))?;
            // FOR UPDATE predicates may have been evaluated before a row-lock
            // wait. Check the current clock again after every admission lock.
            let session_expires_at: Option<DateTime<Utc>> = sqlx::query_scalar(
                "SELECT expires_at FROM sessions WHERE id=$1 AND user_id=$2 \
                AND expires_at>clock_timestamp()",
            )
            .bind(principal.sid)
            .bind(user)
            .fetch_optional(&mut *transaction)
            .await
            .map_err(database_error)?;
            let session_expires_at =
                session_expires_at.ok_or_else(|| AuthError::InvalidToken.into_response())?;
            if Utc::now() >= principal.expires_at {
                return Err(AuthError::TokenExpired.into_response().into());
            }
            Ok((
                transaction,
                user,
                actor_name,
                role,
                settings,
                session_expires_at,
            ))
        };
        let (transaction, user, actor_name, role, settings, session_expires_at) =
            tokio::time::timeout(control::ADMISSION_TIMEOUT, database)
                .await
                .map_err(|_| {
                    response_error(
                        StatusCode::SERVICE_UNAVAILABLE,
                        "Room authorization is busy; try again",
                    )
                })??;
        if manager.drain.is_draining() {
            return Err(response_error(
                StatusCode::SERVICE_UNAVAILABLE,
                "Server is shutting down",
            ));
        }
        if let Some(runtime) = runtime.as_ref() {
            let state = runtime.read().await;
            if state.deleting
                || !manager
                    .rooms
                    .read()
                    .get(&room_id)
                    .is_some_and(|current| Arc::ptr_eq(current, runtime))
            {
                return Err(response_error(
                    StatusCode::SERVICE_UNAVAILABLE,
                    "Room is no longer active",
                ));
            }
        }
        Ok(Self {
            manager,
            room_id,
            user,
            session: principal.sid,
            expires_at: principal.expires_at,
            session_expires_at,
            actor_name,
            role,
            settings,
            runtime,
            transaction: Some(transaction),
            _identity: identity,
            _control: control,
        })
    }

    fn require(&self, minimum: roles::Role) -> Result<(), RoomError> {
        if self.role < minimum {
            return Err(Refusal::Forbidden("Insufficient room permissions".into()).into());
        }
        Ok(())
    }

    /// The admitted transaction, until a path commits it. The transaction stays
    /// an `Option` because `execute` commits it inside the persistence future
    /// that borrows this context for the change before it.
    fn connection(&mut self) -> Result<&mut PgConnection, RoomError> {
        self.transaction.as_deref_mut().ok_or_else(settled)
    }

    async fn recheck_expiry(&mut self) -> Result<(), RoomError> {
        let session = self.session;
        let user = self.user;
        let expiry: Option<DateTime<Utc>> = sqlx::query_scalar(
            "SELECT expires_at FROM sessions \
            WHERE id=$1 AND user_id=$2 AND expires_at>clock_timestamp()",
        )
        .bind(session)
        .bind(user)
        .fetch_optional(self.connection()?)
        .await?;
        self.session_expires_at =
            expiry.ok_or_else(|| Refusal::Unauthorized("Sign-in expired; sign in again".into()))?;
        if Utc::now() >= self.expires_at {
            return Err(Refusal::Unauthorized("Sign-in expired; sign in again".into()).into());
        }
        Ok(())
    }

    async fn execute(mut self, command: Command) -> Result<Value, RoomError> {
        let command = match command {
            Command::Lobby(target, request) => return self.lobby_action(target, request).await,
            command => command,
        };
        if let Some(runtime) = self.runtime.as_ref() {
            let mut room = runtime.write().await;
            if !room.admin_mutations.reserve(std::time::Instant::now()) {
                return Err(Refusal::RateLimited(
                    "Room administration changes are rate limited".into(),
                )
                .into());
            }
        }
        let manager = self.manager.clone();
        let room_id = self.room_id.clone();
        let runtime = self.runtime.clone();
        let persistence = async {
            let (publication, response) = self.prepare(command).await?;
            self.recheck_expiry().await?;
            self.transaction
                .take()
                .ok_or_else(settled)?
                .commit()
                .await?;
            Ok((publication, response))
        };
        let (publication, response) = if let Some(runtime) = runtime.as_ref() {
            manager.persist_room(&room_id, runtime, persistence).await?
        } else {
            let result = tokio::time::timeout(control::PERSISTENCE_TIMEOUT, persistence)
                .await
                .unwrap_or_else(|_| {
                    Err(sqlx::Error::Protocol(
                        "Room administration commit status is unknown".into(),
                    )
                    .into())
                });
            if result
                .as_ref()
                .is_err_and(control::persistence_is_indeterminate)
            {
                manager
                    .deleting_rooms
                    .write()
                    .entry(room_id.clone())
                    .or_insert_with(Uuid::new_v4);
            }
            result?
        };
        self.publish(publication).await;
        Ok(response)
    }

    async fn prepare(&mut self, command: Command) -> Result<(Publication, Value), RoomError> {
        match command {
            Command::Settings(patch) => self.settings_change(patch).await,
            Command::Role(target, role) => self.role_change(target, role).await,
            Command::Unban(id) => self.unban(id).await,
            Command::Report(id, status) => self.resolve_report(id, status).await,
            Command::Moderate(request) => self.moderate(request).await,
            Command::Sanction(request) => self.sanction(request).await,
            Command::Lobby(..) => {
                unreachable!("lobby uses its read-only authorization transaction")
            }
        }
    }

    async fn lobby_action(
        mut self,
        target: ParticipantId,
        request: LobbyRequest,
    ) -> Result<Value, RoomError> {
        if request
            .reason
            .as_ref()
            .is_some_and(|value| !moderation::valid_reason(value))
        {
            return Err(Refusal::Invalid(
                "Moderation reason must be at most 256 bytes without control characters".into(),
            )
            .into());
        }
        self.recheck_expiry().await?;
        let control = self
            ._control
            .take()
            .ok_or_else(|| Refusal::NotFound("The waiting room is no longer active".into()))?;
        let expires = self.expires_at.min(self.session_expires_at);
        let authorize = move || {
            if Utc::now() >= expires {
                return Err(Refusal::Unauthorized("Sign-in expired; sign in again".into()).into());
            }
            Ok(())
        };
        let control = super::control::RoomControl::from_guard(control);
        // Retain users/session/room row locks across the helper's preference
        // lookup. Its final synchronous callback runs after the final await.
        let operation = async {
            match request.action {
                moderation::LobbyAction::Admit => {
                    self.manager
                        .admit_authorized_lobby(&self.room_id, &target, control, authorize)
                        .await
                }
                moderation::LobbyAction::Deny => {
                    self.manager
                        .deny_authorized_lobby(
                            &self.room_id,
                            &target,
                            request.reason,
                            control,
                            authorize,
                        )
                        .await
                }
            }
        };
        tokio::time::timeout(control::PERSISTENCE_TIMEOUT, operation)
            .await
            .map_err(|_| {
                Refusal::TimedOut("Waiting-room change timed out; refresh this room".into())
            })?
            .map_err(|_| {
                if Utc::now() >= expires {
                    Refusal::Unauthorized("Sign-in expired; sign in again".into())
                } else {
                    Refusal::Conflict(
                        "Waiting-room change failed; refresh and check room capacity and access"
                            .into(),
                    )
                }
            })?;
        self.transaction
            .take()
            .ok_or_else(settled)?
            .commit()
            .await?;
        Ok(json!({"updated":true}))
    }

    async fn sanction(
        &mut self,
        request: SanctionRequest,
    ) -> Result<(Publication, Value), RoomError> {
        let kind = match request.kind {
            moderation::SanctionKind::Camera => moderation::PunitiveKind::CamBanned,
            moderation::SanctionKind::Chat => moderation::PunitiveKind::Muted,
        };
        if request
            .reason
            .as_ref()
            .is_some_and(|value| !moderation::valid_reason(value))
        {
            return Err(Refusal::Invalid(
                "Moderation reason must be at most 256 bytes without control characters".into(),
            )
            .into());
        }
        let runtime = self
            .runtime
            .as_ref()
            .ok_or_else(|| Refusal::NotFound("The participant is no longer in this room".into()))?;
        let room = runtime.read().await;
        let person = room
            .participants
            .get(&request.target_participant_id)
            .ok_or_else(|| Refusal::NotFound("The participant is no longer in this room".into()))?;
        let participants =
            super::moderation_cohort(&room, &request.target_participant_id, self.role)
                .map_err(|_| Refusal::Forbidden("Insufficient room permissions".into()))?;
        let lobby = super::guest_ip_lobby_cohort(&room, person.authenticated, person.ip, self.role)
            .map_err(|_| Refusal::Forbidden("Insufficient room permissions".into()))?;
        let key = super::SanctionKey::for_identity(
            &request.target_participant_id,
            person.authenticated,
            person.ip,
        );
        if super::punitive_cohort_matches(&room, &participants, &lobby, &key, kind, request.enabled)
        {
            return Ok((Publication::None, json!({"updated":true})));
        }
        let actor = ParticipantId::from(self.user);
        let event = moderation::ModerationEvent::new(
            moderation::ModerationAction::for_punitive(kind, request.enabled),
            moderation::Actor {
                id: &actor,
                name: &self.actor_name,
            },
            moderation::Target {
                id: request.target_participant_id.into(),
                name: &person.name,
                authenticated: person.authenticated,
                ip: person.ip,
            },
            request.reason.as_deref(),
            None,
            None,
        );
        let publication = SanctionPublication {
            target: request.target_participant_id,
            participants,
            lobby,
            authenticated: person.authenticated,
            ip: person.ip,
            kind,
            enabled: request.enabled,
        };
        drop(room);
        let room_id = self.room_id.clone();
        let sanction = moderation::Sanction {
            identity: moderation::SanctionIdentity::of(
                &request.target_participant_id,
                publication.authenticated,
                publication.ip,
            )?,
            reason: request.reason.as_deref(),
            applied_by: self.user,
        };
        moderation::write_punitive_state(
            self.connection()?,
            &room_id,
            sanction,
            kind,
            request.enabled,
        )
        .await?;
        moderation::record_event(
            self.connection()?,
            &room_id,
            &event,
            moderation::MAX_MODERATION_EVENTS,
        )
        .await?;
        Ok((Publication::Sanction(publication), json!({"updated":true})))
    }

    async fn settings_change(
        &mut self,
        patch: SettingsPatch,
    ) -> Result<(Publication, Value), RoomError> {
        self.require(roles::Role::Admin)?;
        let updated = patch.apply(&self.settings)?;
        let hash = match patch.password.as_ref() {
            Some(Some(password)) => {
                if let Some(runtime) = self.runtime.as_ref() {
                    let mut room = runtime.write().await;
                    let now = std::time::Instant::now();
                    if room.last_password_hash_at.is_some_and(|previous| {
                        now.duration_since(previous) < super::ROOM_PASSWORD_HASH_COOLDOWN
                    }) {
                        return Err(Refusal::RateLimited(
                            "Room password updates are rate limited".into(),
                        )
                        .into());
                    }
                    room.last_password_hash_at = Some(now);
                }
                Some(Some(self.manager.hash_room_password(password).await?))
            }
            Some(None) => Some(None),
            None => None,
        };
        let room_id = self.room_id.clone();
        sqlx::query(
            "UPDATE rooms SET moderated=$2,lobby_enabled=$3,guests_allowed=$4,\
            guests_can_broadcast=$5,max_broadcasters=$6,max_participants=$7,\
            allow_screen_sharing=$8,allow_chat=$9,allow_video=$10,require_registration=$11,\
            invite_only=$12,push_to_talk=$13,secret=$14,password_hash=CASE WHEN $15 THEN $16 \
            ELSE password_hash END,updated_at=now() WHERE id=$1",
        )
        .bind(&room_id)
        .bind(updated.moderated)
        .bind(updated.lobby_enabled)
        .bind(updated.guests_allowed)
        .bind(updated.guests_can_broadcast)
        .bind(updated.max_broadcasters)
        .bind(updated.max_participants)
        .bind(updated.allow_screen_sharing)
        .bind(updated.allow_chat)
        .bind(updated.allow_video)
        .bind(updated.require_registration)
        .bind(updated.invite_only)
        .bind(updated.push_to_talk)
        .bind(updated.secret)
        .bind(hash.is_some())
        .bind(hash.clone().flatten())
        .execute(self.connection()?)
        .await?;
        let view = RoomSettingsView::from(&updated);
        let response = json!({"role":self.role.name(),"settings":view});
        Ok((Publication::Settings(updated, hash), response))
    }

    async fn role_change(
        &mut self,
        target: Uuid,
        new_role: roles::Role,
    ) -> Result<(Publication, Value), RoomError> {
        let room_id = self.room_id.clone();
        let current = roles::current_role(self.connection()?, &room_id, target).await?;
        let online = if let Some(runtime) = self.runtime.as_ref() {
            let room = runtime.read().await;
            room.participants
                .get(&ParticipantId::from(target))
                .filter(|person| person.authenticated)
                .map(|person| person.role)
        } else {
            None
        };
        let current = current
            .or(online)
            .ok_or_else(|| Refusal::NotFound("Member not found in this room".into()))?;
        if new_role < roles::Role::User || !self.role.can_set_role(current, new_role) {
            return Err(Refusal::Forbidden("Insufficient room permissions".into()).into());
        }
        let setter = self.user;
        roles::set_role(self.connection()?, &room_id, &target, new_role, &setter).await?;
        Ok((Publication::Role(target, new_role), json!({"updated":true})))
    }

    async fn unban(&mut self, id: Uuid) -> Result<(Publication, Value), RoomError> {
        self.require(roles::Role::Admin)?;
        let room_id = self.room_id.clone();
        let actor = ParticipantId::from(self.user);
        let actor_name = self.actor_name.clone();
        let removed = moderation::remove_ban(
            self.connection()?,
            &room_id,
            id,
            moderation::Actor {
                id: &actor,
                name: &actor_name,
            },
        )
        .await?
        .ok_or_else(|| Refusal::NotFound("Ban not found in this room".into()))?;
        let address = removed.user_id.is_none().then_some(removed.ip).flatten();
        Ok((
            Publication::Unban(removed.user_id, address),
            json!({"removed":true}),
        ))
    }

    async fn resolve_report(
        &mut self,
        id: Uuid,
        status: moderation::ReportResolution,
    ) -> Result<(Publication, Value), RoomError> {
        let room_id = self.room_id.clone();
        let actor = ParticipantId::from(self.user);
        let actor_name = self.actor_name.clone();
        let resolved = moderation::resolve_report(
            self.connection()?,
            &room_id,
            id,
            status,
            moderation::Actor {
                id: &actor,
                name: &actor_name,
            },
        )
        .await?;
        if !resolved {
            return Err(Refusal::NotFound("Open report not found in this room".into()).into());
        }
        Ok((
            Publication::None,
            json!({"reportId":id,"status":status.status()}),
        ))
    }

    async fn moderate(
        &mut self,
        request: ModerationRequest,
    ) -> Result<(Publication, Value), RoomError> {
        request.validate()?;
        let runtime = self
            .runtime
            .as_ref()
            .ok_or_else(|| Refusal::NotFound("The participant is no longer in this room".into()))?;
        let room = runtime.read().await;
        let target = room
            .participants
            .get(&request.target_participant_id)
            .ok_or_else(|| Refusal::NotFound("The participant is no longer in this room".into()))?;
        if !self.role.can_moderate(target.role) {
            return Err(Refusal::Forbidden("Insufficient room permissions".into()).into());
        }
        let ban = match request.action {
            moderation::ModerationCommand::Ban => true,
            moderation::ModerationCommand::Kick => false,
        };
        let participants = if ban {
            super::moderation_cohort(&room, &request.target_participant_id, self.role)
                .map_err(|_| Refusal::Forbidden("Insufficient room permissions".into()))?
        } else {
            vec![request.target_participant_id]
        };
        let lobby = if ban {
            super::guest_ip_lobby_cohort(&room, target.authenticated, target.ip, self.role)
                .map_err(|_| Refusal::Forbidden("Insufficient room permissions".into()))?
        } else {
            Vec::new()
        };
        let publication = RemovalPublication {
            ban,
            participants,
            lobby,
            authenticated: target.authenticated,
            ip: target.ip,
            name: target.name.clone(),
            reason: request.reason.clone(),
            duration_seconds: request.duration_seconds,
        };
        drop(room);
        if ban {
            runtime
                .write()
                .await
                .social
                .reserve_ban()
                .map_err(|_| Refusal::Conflict("Room ban capacity reached".into()))?;
        }
        let room_id = self.room_id.clone();
        let actor = ParticipantId::from(self.user);
        let expiry = request.duration_seconds.and_then(|duration| {
            Utc::now().checked_add_signed(chrono::Duration::seconds(duration as i64))
        });
        let event = moderation::ModerationEvent::new(
            if ban {
                moderation::ModerationAction::Ban
            } else {
                moderation::ModerationAction::Kick
            },
            moderation::Actor {
                id: &actor,
                name: &self.actor_name,
            },
            moderation::Target {
                id: request.target_participant_id.into(),
                name: &publication.name,
                authenticated: publication.authenticated,
                ip: publication.ip,
            },
            request.reason.as_deref(),
            expiry,
            request.report_id,
        );
        if ban {
            let sanction = moderation::Sanction {
                identity: moderation::SanctionIdentity::of(
                    &request.target_participant_id,
                    publication.authenticated,
                    publication.ip,
                )?,
                reason: request.reason.as_deref(),
                applied_by: self.user,
            };
            moderation::write_ban(self.connection()?, &room_id, sanction, expiry).await?;
        }
        moderation::record_event(
            self.connection()?,
            &room_id,
            &event,
            moderation::MAX_MODERATION_EVENTS,
        )
        .await?;
        Ok((Publication::Moderate(publication), json!({"updated":true})))
    }

    async fn publish(mut self, publication: Publication) {
        let Some(runtime) = self.runtime.as_ref() else {
            return;
        };
        let mut room = runtime.write().await;
        // Control and the creation marker still pin this exact generation.
        let revoked = match publication {
            Publication::Settings(settings, password) => {
                let view = RoomSettingsView::from(&settings);
                room.settings = Some(settings);
                if let Some(password) = password {
                    room.password_hash = password;
                }
                room.broadcast_all(&ServerMessage::RoomSettingsChanged { settings: view });
                room.policy_revision = room.policy_revision.wrapping_add(1);
                room.notify_lobby_status();
                RoomManager::revoke_unauthorized_producers(
                    &mut room,
                    None,
                    "Room policy no longer permits this producer",
                )
            }
            Publication::Role(target, role) => room.publish_role(
                &ParticipantId::from(target),
                role,
                ParticipantId::from(self.user),
            ),
            Publication::Unban(user, ip) => {
                room.publish_unban(user.map(ParticipantId::from), ip, Vec::new());
                return;
            }
            Publication::Moderate(publication) => {
                let sessions = room.publish_removal(publication);
                drop(room);
                self._control.take();
                for session in sessions {
                    let media_participant_id = RoomManager::media_participant_id(
                        &self.room_id,
                        &session.participant_id,
                        session.media_session_id,
                    );
                    if let Err(error) = self
                        .manager
                        .media_server
                        .transport_manager()
                        .remove_participant(&media_participant_id)
                        .await
                    {
                        tracing::warn!(%error, "Administered participant media cleanup failed");
                    }
                }
                return;
            }
            Publication::Sanction(publication) => room.publish_sanction(&publication),
            Publication::None => return,
        };
        let active = room.active_speaker_observer.clone();
        let audio = room.audio_level_observer.clone();
        drop(room);
        // Publication finishes before control admission opens. Native cleanup
        // targets immutable media session ids, so a replacement cannot be closed.
        self._control.take();
        self.manager
            .close_revoked_producers(&self.room_id, revoked, active, audio)
            .await;
    }
}

async fn admit(
    server: &SignalingServer,
    headers: &HeaderMap,
    id: String,
) -> Result<Context, api::RoomApiError> {
    let principal = account::authenticated_principal(server, headers)
        .await
        .map_err(IntoResponse::into_response)?;
    let room_id =
        RoomId::new(id).map_err(|_| response_error(StatusCode::BAD_REQUEST, "Invalid room"))?;
    Context::admit(server.room_manager().clone(), room_id, principal).await
}

type Response = (HeaderMap, Json<Value>);

/// GET /api/rooms/:id/administration.
pub(crate) async fn overview(
    State(server): State<SignalingServer>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Result<Response, api::RoomApiError> {
    let _permit = api::acquire_room_api_request(&server)?;
    let mut context = admit(&server, &headers, id).await?;
    let view = RoomSettingsView::from(&context.settings);
    let response = json!({"role":context.role.name(),"settings":view});
    context
        .transaction
        .take()
        .ok_or_else(settled)
        .map_err(database_error)?
        .commit()
        .await
        .map_err(database_error)?;
    Ok((private_headers(), Json(response)))
}

async fn mutate(
    server: SignalingServer,
    headers: HeaderMap,
    id: String,
    command: Command,
) -> Result<Response, api::RoomApiError> {
    let permit = api::acquire_room_api_request(&server)?;
    let context = admit(&server, &headers, id).await?;
    let result = tokio::spawn(async move {
        let _permit = permit;
        context.execute(command).await
    })
    .await
    .map_err(|_| {
        response_error(
            StatusCode::SERVICE_UNAVAILABLE,
            "Room administration operation failed",
        )
    })?
    .map_err(database_error)?;
    Ok((private_headers(), Json(result)))
}

pub(crate) async fn patch_settings(
    State(server): State<SignalingServer>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Json(patch): Json<SettingsPatch>,
) -> Result<Response, api::RoomApiError> {
    mutate(server, headers, id, Command::Settings(patch)).await
}

pub(crate) async fn set_role(
    State(server): State<SignalingServer>,
    Path((id, target)): Path<(String, Uuid)>,
    headers: HeaderMap,
    Json(request): Json<RoleRequest>,
) -> Result<Response, api::RoomApiError> {
    mutate(server, headers, id, Command::Role(target, request.role)).await
}

pub(crate) async fn remove_ban(
    State(server): State<SignalingServer>,
    Path((id, ban)): Path<(String, Uuid)>,
    headers: HeaderMap,
) -> Result<Response, api::RoomApiError> {
    mutate(server, headers, id, Command::Unban(ban)).await
}

pub(crate) async fn resolve_report(
    State(server): State<SignalingServer>,
    Path((id, report)): Path<(String, Uuid)>,
    headers: HeaderMap,
    Json(request): Json<ReportRequest>,
) -> Result<Response, api::RoomApiError> {
    mutate(server, headers, id, Command::Report(report, request.status)).await
}

pub(crate) async fn moderate(
    State(server): State<SignalingServer>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Json(request): Json<ModerationRequest>,
) -> Result<Response, api::RoomApiError> {
    request.validate().map_err(database_error)?;
    mutate(server, headers, id, Command::Moderate(request)).await
}

pub(crate) async fn lobby_action(
    State(server): State<SignalingServer>,
    Path((id, target)): Path<(String, String)>,
    headers: HeaderMap,
    Json(request): Json<LobbyRequest>,
) -> Result<Response, api::RoomApiError> {
    let target = target
        .parse()
        .map_err(|_| response_error(StatusCode::BAD_REQUEST, "Invalid participant"))?;
    mutate(server, headers, id, Command::Lobby(target, request)).await
}

pub(crate) async fn sanction(
    State(server): State<SignalingServer>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Json(request): Json<SanctionRequest>,
) -> Result<Response, api::RoomApiError> {
    mutate(server, headers, id, Command::Sanction(request)).await
}

/// GET /api/rooms/:id/administration/:section?offset=N.
pub(crate) async fn list(
    State(server): State<SignalingServer>,
    Path((id, section)): Path<(String, String)>,
    headers: HeaderMap,
    Query(query): Query<PageQuery>,
) -> Result<axum::response::Response, api::RoomApiError> {
    let _permit = api::acquire_room_api_request(&server)?;
    let offset = query.offset().map_err(database_error)?;
    let section: Section = section
        .parse()
        .map_err(|()| response_error(StatusCode::NOT_FOUND, "Administration page not found"))?;
    let mut context = admit(&server, &headers, id).await?;
    let response =
        tokio::time::timeout(control::PERSISTENCE_TIMEOUT, context.list(section, offset))
            .await
            .map_err(|_| {
                response_error(
                    StatusCode::SERVICE_UNAVAILABLE,
                    "Administration page timed out",
                )
            })?
            .map_err(database_error)?;
    context
        .transaction
        .take()
        .ok_or_else(settled)
        .map_err(database_error)?
        .commit()
        .await
        .map_err(database_error)?;
    Ok((private_headers(), response).into_response())
}

/// A page of a saved room's administration listing, named by what it lists.
pub(crate) enum AdministrationPage {
    Members(MembersPage),
    Bans(BansPage),
    Reports(ReportsPage),
    History(HistoryPage),
    Lobby(LobbyPage),
}

impl IntoResponse for AdministrationPage {
    fn into_response(self) -> axum::response::Response {
        match self {
            Self::Members(page) => Json(page).into_response(),
            Self::Bans(page) => Json(page).into_response(),
            Self::Reports(page) => Json(page).into_response(),
            Self::History(page) => Json(page).into_response(),
            Self::Lobby(page) => Json(page).into_response(),
        }
    }
}

/// The listings an administration page can show, named as the route names them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Section {
    Members,
    Bans,
    Reports,
    History,
    Lobby,
}

impl std::str::FromStr for Section {
    type Err = ();

    fn from_str(name: &str) -> Result<Self, Self::Err> {
        match name {
            "members" => Ok(Self::Members),
            "bans" => Ok(Self::Bans),
            "reports" => Ok(Self::Reports),
            "history" => Ok(Self::History),
            "lobby" => Ok(Self::Lobby),
            _ => Err(()),
        }
    }
}

/// A member row as the merged roster-and-live listing reads it.
#[derive(sqlx::FromRow)]
struct MemberRow {
    id: Uuid,
    name: String,
    role: roles::Role,
    authenticated: bool,
    online: bool,
}

/// Keeps one page plus the lookahead row that says whether more follow.
fn page<T>(mut rows: Vec<T>) -> (Vec<T>, bool) {
    let has_more = rows.len() > PAGE_SIZE;
    rows.truncate(PAGE_SIZE);
    (rows, has_more)
}

impl Context {
    async fn list(
        &mut self,
        section: Section,
        offset: i64,
    ) -> Result<AdministrationPage, RoomError> {
        let room_id = self.room_id.clone();
        let limit = (PAGE_SIZE + 1) as i64;
        Ok(match section {
            Section::Lobby => {
                let mut rows = if let Some(runtime) = self.runtime.as_ref() {
                    runtime
                        .read()
                        .await
                        .lobby
                        .values()
                        .map(|entry| LobbyEntry {
                            participant_id: entry.participant_id,
                            display_name: entry.name.clone(),
                            authenticated: entry.authenticated,
                            role: entry.role,
                        })
                        .collect::<Vec<_>>()
                } else {
                    Vec::new()
                };
                rows.sort_by(|left, right| {
                    left.display_name
                        .cmp(&right.display_name)
                        .then(left.participant_id.cmp(&right.participant_id))
                });
                let rows = rows
                    .into_iter()
                    .skip(offset as usize)
                    .take(PAGE_SIZE + 1)
                    .collect();
                let (lobby, has_more) = page(rows);
                AdministrationPage::Lobby(LobbyPage { lobby, has_more })
            }
            Section::Members => {
                let online = if let Some(runtime) = self.runtime.as_ref() {
                    runtime
                        .read()
                        .await
                        .participants
                        .values()
                        .map(|person| {
                            json!({
                                "id": person.id,
                                "name": person.name,
                                "role": person.role as i16,
                                "authenticated": person.authenticated,
                            })
                        })
                        .collect::<Vec<_>>()
                } else {
                    Vec::new()
                };
                // Merge saved membership and current participants before paging.
                let rows: Vec<MemberRow> = sqlx::query_as(
                    "WITH roster AS (SELECT owner_id AS user_id, 5::smallint AS role FROM rooms \
                        WHERE id = $1
                                     UNION ALL
                                     SELECT rr.user_id, rr.role FROM room_roles rr \
                                     JOIN rooms r ON r.id = rr.room_id
                                     WHERE rr.room_id = $1 AND rr.user_id <> r.owner_id),
                          live AS (SELECT * FROM jsonb_to_recordset($3)
                                   AS p(id uuid, name text, role smallint, authenticated boolean)),
                          combined AS (SELECT u.id AS id, u.display_name AS name, roster.role \
                          AS role,
                                              true AS authenticated,
                                              EXISTS(SELECT FROM live WHERE live.id = u.id) AS \
                                              online
                                       FROM roster JOIN users u ON u.id = roster.user_id
                                       UNION ALL
                                       SELECT id, name, role, authenticated, true FROM live
                                       WHERE NOT EXISTS(SELECT FROM roster \
                                       WHERE roster.user_id = live.id))
                     SELECT id, name, role, authenticated, online FROM combined
                     ORDER BY name, id LIMIT $4 OFFSET $2",
                )
                .bind(&room_id)
                .bind(offset)
                .bind(sqlx::types::Json(online))
                .bind(limit)
                .fetch_all(self.connection()?)
                .await?;
                let (rows, has_more) = page(rows);
                let members = rows
                    .into_iter()
                    .map(|row| MemberEntry {
                        user_id: UserId::from(row.id),
                        display_name: row.name,
                        role: row.role,
                        online: row.online,
                        authenticated: row.authenticated,
                    })
                    .collect();
                AdministrationPage::Members(MembersPage { members, has_more })
            }
            Section::Bans => {
                self.require(roles::Role::Admin)?;
                let rows =
                    moderation::list_bans(self.connection()?, &room_id, offset, limit).await?;
                let (bans, has_more) = page(rows);
                AdministrationPage::Bans(BansPage { bans, has_more })
            }
            Section::Reports => {
                let rows =
                    moderation::list_reports(self.connection()?, &room_id, offset, limit).await?;
                let (reports, has_more) = page(rows);
                AdministrationPage::Reports(ReportsPage { reports, has_more })
            }
            Section::History => {
                let owner = self.role == roles::Role::Owner;
                // list_events also serves the socket from a pool; here it runs inside
                // the current users -> sessions -> room authorization transaction.
                let rows =
                    moderation::list_events(self.connection()?, &room_id, offset, limit).await?;
                let (rows, has_more) = page(rows);
                let events = rows
                    .into_iter()
                    .map(|event| ModerationEventView::new(event, owner))
                    .collect();
                AdministrationPage::History(HistoryPage { events, has_more })
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ids::fixtures::{pid, rid};

    #[test]
    fn patch_preserves_nullable_contract_and_refuses_unknown_fields() {
        let unchanged: SettingsPatch = serde_json::from_value(json!({})).unwrap();
        assert!(unchanged.password.is_none());
        let cleared: SettingsPatch =
            serde_json::from_value(json!({"password":null,"maxParticipants":null})).unwrap();
        assert!(matches!(cleared.password, Some(None)));
        assert_eq!(cleared.max_participants, Some(None));
        assert!(
            serde_json::from_value::<SettingsPatch>(json!({"ownerId":Uuid::new_v4()})).is_err()
        );
        assert!(serde_json::from_value::<SettingsPatch>(json!({"allowChat":"yes"})).is_err());
    }

    #[test]
    fn patch_checks_effective_combined_limits_without_changing_other_settings() {
        let current = settings::RoomSettings::defaults(&rid("saved"));
        let patch: SettingsPatch =
            serde_json::from_value(json!({"maxParticipants":2,"maxBroadcasters":3})).unwrap();
        assert!(patch.apply(&current).is_err());
        let patch: SettingsPatch = serde_json::from_value(json!({"maxParticipants":0})).unwrap();
        assert!(patch.apply(&current).is_err());
        let patch: SettingsPatch = serde_json::from_value(json!({"password":"short"})).unwrap();
        assert!(patch.apply(&current).is_err());
        let patch: SettingsPatch = serde_json::from_value(json!({"guestsAllowed":false})).unwrap();
        let updated = patch.apply(&current).unwrap();
        assert!(!updated.guests_allowed);
        assert_eq!(updated.allow_chat, current.allow_chat);
        assert_eq!(updated.owner_id, current.owner_id);
    }

    #[test]
    fn pagination_and_role_hierarchy_are_bounded() {
        assert_eq!(PageQuery::default().offset().unwrap(), 0);
        assert!(
            PageQuery {
                offset: Some(MAX_OFFSET + 1)
            }
            .offset()
            .is_err()
        );
        assert!(!roles::Role::Moderator.can_set_role(roles::Role::Admin, roles::Role::User));
        assert!(!roles::Role::Admin.can_set_role(roles::Role::User, roles::Role::Admin));
        assert!(roles::Role::Owner.can_set_role(roles::Role::Admin, roles::Role::Moderator));
    }

    #[test]
    fn administration_actions_keep_their_wire_strings() {
        use moderation::{LobbyAction, ModerationCommand, SanctionKind};
        fn keep_wire_strings<T>(all: &[T], rows: &[(T, &str)], unknown: &[&str])
        where
            T: Copy + serde::Serialize + serde::de::DeserializeOwned + PartialEq + std::fmt::Debug,
        {
            assert_eq!(rows.len(), all.len(), "one wire string per variant");
            for &variant in all {
                let (_, wire) = rows
                    .iter()
                    .find(|(row, _)| *row == variant)
                    .unwrap_or_else(|| panic!("{variant:?} has no wire string"));
                assert_eq!(serde_json::to_value(variant).unwrap(), json!(wire));
                assert_eq!(serde_json::from_value::<T>(json!(wire)).unwrap(), variant);
            }
            for wire in unknown {
                assert!(serde_json::from_value::<T>(json!(wire)).is_err(), "{wire}");
            }
        }
        keep_wire_strings(
            &LobbyAction::ALL,
            &[(LobbyAction::Admit, "admit"), (LobbyAction::Deny, "deny")],
            &["Admit", "approve", "kick", ""],
        );
        keep_wire_strings(
            &SanctionKind::ALL,
            &[
                (SanctionKind::Camera, "camera"),
                (SanctionKind::Chat, "chat"),
            ],
            &["Camera", "microphone", "mute", ""],
        );
        keep_wire_strings(
            &ModerationCommand::ALL,
            &[
                (ModerationCommand::Kick, "kick"),
                (ModerationCommand::Ban, "ban"),
            ],
            &["Kick", "unban", "mute", ""],
        );
        // The HTTP bodies carry the same vocabulary, so their extractor refuses anything else.
        let target = pid("target").to_string();
        let lobby: LobbyRequest = serde_json::from_value(json!({"action": "deny"})).unwrap();
        assert_eq!(lobby.action, LobbyAction::Deny);
        let sanction: SanctionRequest = serde_json::from_value(
            json!({"targetParticipantId": target, "kind": "camera", "enabled": true}),
        )
        .unwrap();
        assert_eq!(sanction.kind, SanctionKind::Camera);
        let command: ModerationRequest =
            serde_json::from_value(json!({"action": "ban", "targetParticipantId": target}))
                .unwrap();
        assert_eq!(command.action, ModerationCommand::Ban);
        assert!(serde_json::from_value::<LobbyRequest>(json!({"action": "promote"})).is_err());
        assert!(
            serde_json::from_value::<SanctionRequest>(
                json!({"targetParticipantId": target, "kind": "microphone", "enabled": true})
            )
            .is_err()
        );
        assert!(
            serde_json::from_value::<ModerationRequest>(
                json!({"action": "mute", "targetParticipantId": target})
            )
            .is_err()
        );
    }

    #[test]
    fn kicks_take_no_duration_and_bans_last_one_second_to_ten_years() {
        use moderation::ModerationCommand::{Ban, Kick};
        // Ten years of 365 days, in seconds.
        let ten_years = 315_360_000;
        for (action, duration_seconds, accepted) in [
            (Kick, None, true),
            (Kick, Some(0), false),
            (Kick, Some(1), false),
            (Kick, Some(ten_years), false),
            (Ban, None, true),
            (Ban, Some(0), false),
            (Ban, Some(1), true),
            (Ban, Some(ten_years), true),
            (Ban, Some(ten_years + 1), false),
        ] {
            let outcome = ModerationRequest {
                action,
                target_participant_id: pid("target"),
                reason: None,
                duration_seconds,
                report_id: None,
            }
            .validate();
            if accepted {
                assert!(
                    outcome.is_ok(),
                    "{action:?} {duration_seconds:?} is accepted"
                );
            } else {
                assert!(
                    matches!(
                        &outcome,
                        Err(RoomError::Refused(Refusal::Invalid(message)))
                            if message == "Ban duration must be between 1 second and 10 years"
                    ),
                    "{action:?} {duration_seconds:?} is refused as an invalid duration"
                );
            }
        }
    }
}

#[cfg(test)]
#[path = "administration_tests.rs"]
mod integration_tests;
