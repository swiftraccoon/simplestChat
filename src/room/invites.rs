//! Room invitations and memberships: an admin mints a code that grants a role
//! in the room, whoever redeems it becomes a member (never demoted), and an
//! account can list the rooms it belongs to.

use crate::auth::{account, types::AuthError};
use crate::ids::RoomId;
use crate::invite_codes;
use crate::room::api::{
    RoomApiError, RoomListItem, RoomListRow, acquire_room_api_request, room_database_error,
    room_list_item,
};
use crate::room::refusal::{Refusal, RoomError};
use crate::room::roles::{self, Role};
use crate::room::settings;
use crate::secret::SecretString;
use crate::signaling::SignalingServer;
use axum::{
    Json,
    extract::{Path, Query, State},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::{PgConnection, PgPool};
use uuid::Uuid;

/// Live (unused, unexpired) codes one room may hold.
pub(crate) const MAX_LIVE_ROOM_INVITES: i64 = 20;

/// A code stays usable only while whoever minted it could mint it today: the
/// room's owner, or an admin whose current role is still above the offered
/// role (the same rule `create` applies). A demoted or removed issuer's codes
/// disappear from listings and previews and refuse redemption; promotion
/// restores them. Expects the invitation aliased as `i`.
macro_rules! issuer_still_authorized {
    () => {
        "(EXISTS (SELECT 1 FROM rooms r WHERE r.id = i.room_id AND r.owner_id = i.created_by)
          OR EXISTS (SELECT 1 FROM room_roles rr WHERE rr.room_id = i.room_id
                       AND rr.user_id = i.created_by AND rr.role >= 4 AND rr.role > i.role))"
    };
}
pub(crate) const MAX_INVITE_USES: i32 = 100;
pub(crate) const MAX_INVITE_DAYS: i32 = 30;
const DEFAULT_INVITE_DAYS: i32 = 7;
/// Memberships returned on one page; additional memberships use an ID cursor.
const MEMBERSHIP_PAGE_SIZE: usize = 100;
/// Successful redemptions remain retryable until this many days after expiry.
pub(crate) const INVITE_RECEIPT_RETENTION_DAYS: i32 = 7;

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub(crate) struct RoomInvite {
    pub id: Uuid,
    pub role: Role,
    pub uses_left: i32,
    pub expires_at: DateTime<Utc>,
    pub created_at: DateTime<Utc>,
}

/// The secret is returned once; subsequent listings contain metadata only.
#[derive(Debug, Serialize)]
pub(crate) struct CreatedRoomInvite {
    #[serde(flatten)]
    pub details: RoomInvite,
    pub code: SecretString,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct InviteCodeRequest {
    pub code: SecretString,
}

/// An admin's request for a room code: the role it grants, and its uses and
/// days (1 and 7 when omitted). Any other field is refused, so a misspelt
/// limit fails instead of quietly taking its default.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct CreateRoomInviteRequest {
    pub role: Role,
    pub uses: Option<i32>,
    pub days: Option<i32>,
}

#[derive(Debug, Serialize)]
pub(crate) struct InviteRedemption {
    pub room_id: RoomId,
    pub display_name: String,
    pub role: Role,
}

#[derive(Serialize)]
pub(crate) struct MembershipItem {
    #[serde(flatten)]
    pub room: RoomListItem,
    pub role: Role,
}

#[derive(Serialize)]
pub(crate) struct MembershipPage {
    pub items: Vec<MembershipItem>,
    pub next_cursor: Option<String>,
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct MembershipParams {
    pub after: Option<String>,
}

/// Mint a code for `room_id`; `None` when the room already holds its limit.
async fn insert_room_invite(
    transaction: &mut PgConnection,
    room_id: &RoomId,
    role: Role,
    uses: i32,
    days: i32,
    created_by: Uuid,
) -> Result<Option<CreatedRoomInvite>, RoomError> {
    // Generation fails before any write, so it refuses; the detail is logged.
    let code = invite_codes::generate().map_err(|error| {
        tracing::warn!(%error, "Room invitation code generation failed");
        Refusal::Internal("Invitation could not be created".into())
    })?;
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 71340))")
        .bind(room_id)
        .execute(&mut *transaction)
        .await?;
    let live: i64 = sqlx::query_scalar(concat!(
        "SELECT COUNT(*) FROM invites i
         WHERE i.room_id = $1 AND i.uses_left > 0 AND i.expires_at > now() AND ",
        issuer_still_authorized!()
    ))
    .bind(room_id)
    .fetch_one(&mut *transaction)
    .await?;
    if live >= MAX_LIVE_ROOM_INVITES {
        return Ok(None);
    }
    let invite: RoomInvite = sqlx::query_as(
        "INSERT INTO invites (code_hash, kind, room_id, role, created_by, uses_left, expires_at)
         VALUES ($1, 'room', $2, $3, $4, $5, now() + make_interval(days => $6))
         RETURNING id, role, uses_left, expires_at, created_at",
    )
    .bind(invite_codes::digest(&code))
    .bind(room_id)
    .bind(role)
    .bind(created_by)
    .bind(uses)
    .bind(days)
    .fetch_one(&mut *transaction)
    .await?;
    Ok(Some(CreatedRoomInvite {
        details: invite,
        code: code.into(),
    }))
}

#[cfg(test)]
pub(crate) async fn create_room_invite(
    pool: &PgPool,
    room_id: &RoomId,
    role: Role,
    uses: i32,
    days: i32,
    created_by: Uuid,
) -> Result<Option<CreatedRoomInvite>, RoomError> {
    let mut transaction = pool.begin().await?;
    let invite =
        insert_room_invite(&mut transaction, room_id, role, uses, days, created_by).await?;
    transaction.commit().await?;
    Ok(invite)
}

pub(crate) async fn list_room_invites(
    pool: &PgPool,
    room_id: &RoomId,
) -> Result<Vec<RoomInvite>, sqlx::Error> {
    sqlx::query_as(concat!(
        "SELECT i.id, i.role, i.uses_left, i.expires_at, i.created_at FROM invites i
         WHERE i.room_id = $1 AND i.uses_left > 0 AND i.expires_at > now() AND ",
        issuer_still_authorized!(),
        " ORDER BY i.created_at DESC, i.id"
    ))
    .bind(room_id)
    .fetch_all(pool)
    .await
}

/// Delete every invitation an account issued, room and registration codes
/// alike (their receipts cascade). A credential reset (password change,
/// recovery, passkey replacement or removal) calls this in the same
/// transaction that deletes the account's sessions: whatever a previous holder
/// of the credentials set up to let themselves or others back in goes with them.
pub(crate) async fn revoke_issued_invites(
    executor: impl sqlx::PgExecutor<'_>,
    created_by: Uuid,
) -> Result<u64, sqlx::Error> {
    Ok(sqlx::query("DELETE FROM invites WHERE created_by = $1")
        .bind(created_by)
        .execute(executor)
        .await?
        .rows_affected())
}

pub(crate) async fn revoke_room_invite(
    pool: &PgPool,
    room_id: &RoomId,
    id: Uuid,
) -> Result<bool, sqlx::Error> {
    Ok(
        sqlx::query("DELETE FROM invites WHERE room_id = $1 AND id = $2 AND kind = 'room'")
            .bind(room_id)
            .bind(id)
            .execute(pool)
            .await?
            .rows_affected()
            > 0,
    )
}

/// Spend one use of a room code for `user_id` and grant its role, never a
/// lower one than the account already holds; the owner keeps ownership.
/// A successful account/code pair replays its receipt until seven days after
/// expiry, without spending again or changing a subsequently edited membership.
/// The returned role is the original result, not a current authorization check.
/// `None` when no receipt exists and the code is unknown, exhausted or expired;
/// revocation and receipt expiry also make previous successes unavailable.
pub(crate) async fn redeem_room_invite(
    pool: &PgPool,
    code: &str,
    user_id: Uuid,
) -> Result<Option<(RoomId, String, Role)>, sqlx::Error> {
    let hash = invite_codes::digest(code);
    let mut transaction = pool.begin().await?;
    // Serialize all attempts against this code before checking the receipt.
    // A repeated successful request never spends again or re-grants a role that
    // a moderator has subsequently changed.
    let invitation: Option<(String, Role, Uuid, i32, bool)> = sqlx::query_as(
        "SELECT room_id, role, created_by, uses_left, expires_at > clock_timestamp()
         FROM invites WHERE code_hash = $1 AND kind = 'room'
           AND expires_at > clock_timestamp() - make_interval(days => $2)
         FOR UPDATE",
    )
    .bind(&hash)
    .bind(INVITE_RECEIPT_RETENTION_DAYS)
    .fetch_optional(&mut *transaction)
    .await?;
    let Some((room_id, role, created_by, uses_left, live)) = invitation else {
        return Ok(None);
    };
    let room: Option<(Uuid, String)> =
        sqlx::query_as("SELECT owner_id, display_name FROM rooms WHERE id = $1")
            .bind(&room_id)
            .fetch_optional(&mut *transaction)
            .await?;
    let Some((owner_id, display_name)) = room else {
        return Ok(None);
    };
    let receipt: Option<Role> = sqlx::query_scalar(
        "SELECT granted_role FROM invite_redemptions WHERE invite_hash = $1 AND user_id = $2",
    )
    .bind(&hash)
    .bind(user_id)
    .fetch_optional(&mut *transaction)
    .await?;
    if let Some(role) = receipt {
        transaction.commit().await?;
        return Ok(Some((
            RoomId::new(room_id).map_err(|error| sqlx::Error::Decode(error.into()))?,
            display_name,
            role,
        )));
    }
    if !live || uses_left == 0 {
        return Ok(None);
    }
    // Shared-locked so a demotion committing concurrently waits for this
    // redemption or is seen by it, never slips between the read and the grant.
    let issuer_membership: Option<Role> = sqlx::query_scalar(
        "SELECT role FROM room_roles WHERE room_id = $1 AND user_id = $2 FOR SHARE",
    )
    .bind(&room_id)
    .bind(created_by)
    .fetch_optional(&mut *transaction)
    .await?;
    let issuer = if created_by == owner_id {
        Role::Owner
    } else {
        issuer_membership.unwrap_or(Role::User)
    };
    if issuer < Role::Admin || issuer <= role {
        return Ok(None);
    }
    let granted = if owner_id == user_id {
        Role::Owner
    } else {
        let stored: Role = sqlx::query_scalar(
            "INSERT INTO room_roles (room_id, user_id, role, granted_by)
             VALUES ($1, $2, $3, $4)
             ON CONFLICT (room_id, user_id) DO UPDATE
               SET role = GREATEST(room_roles.role, EXCLUDED.role),
                   granted_by = CASE WHEN EXCLUDED.role > room_roles.role
                                     THEN EXCLUDED.granted_by ELSE room_roles.granted_by END
             RETURNING role",
        )
        .bind(&room_id)
        .bind(user_id)
        .bind(role)
        .bind(created_by)
        .fetch_one(&mut *transaction)
        .await?;
        stored
    };
    sqlx::query("UPDATE invites SET uses_left = uses_left - 1 WHERE code_hash = $1")
        .bind(&hash)
        .execute(&mut *transaction)
        .await?;
    sqlx::query(
        "INSERT INTO invite_redemptions (invite_hash, user_id, granted_role) VALUES ($1, $2, $3)",
    )
    .bind(&hash)
    .bind(user_id)
    .bind(granted)
    .execute(&mut *transaction)
    .await?;
    transaction.commit().await?;
    Ok(Some((
        RoomId::new(room_id).map_err(|error| sqlx::Error::Decode(error.into()))?,
        display_name,
        granted,
    )))
}

/// Read-only preview; possession of the code and an authenticated account may
/// reveal the destination label and offered role, but never joins or grants it.
/// A retained receipt remains previewable for the same account on a retry.
async fn preview_room_invite(
    pool: &PgPool,
    code: &str,
    user_id: Uuid,
) -> Result<Option<(RoomId, String, Role)>, sqlx::Error> {
    sqlx::query_as(concat!(
        "SELECT i.room_id, r.display_name, i.role FROM invites i
         JOIN rooms r ON r.id = i.room_id
         LEFT JOIN invite_redemptions receipt ON receipt.invite_hash = i.code_hash \
         AND receipt.user_id = $2
         WHERE i.code_hash = $1 AND i.kind = 'room'
           AND ((i.uses_left > 0 AND i.expires_at > now() AND ",
        issuer_still_authorized!(),
        ")
             OR (receipt.user_id IS NOT NULL AND i.expires_at > now() - make_interval(days => $3)))"
    ))
    .bind(invite_codes::digest(code))
    .bind(user_id)
    .bind(INVITE_RECEIPT_RETENTION_DAYS)
    .fetch_optional(pool)
    .await
}

/// A directory row joined with the account's stored role.
/// A membership page row: the room as the listings read it plus the member's role.
#[derive(sqlx::FromRow)]
struct MembershipRow {
    #[sqlx(flatten)]
    room: RoomListRow,
    role: Role,
}

pub(crate) struct MembershipBatch {
    pub rows: Vec<(RoomListRow, Role)>,
    pub next_cursor: Option<String>,
}

/// A stable ID-ordered membership page, excluding rooms owned by the account.
/// Room renames do not shift the pagination boundary.
pub(crate) async fn memberships(
    pool: &PgPool,
    user_id: Uuid,
    after: Option<&str>,
) -> Result<MembershipBatch, sqlx::Error> {
    let mut rows: Vec<MembershipRow> = sqlx::query_as(
        "SELECT r.id, r.display_name, r.topic, r.password_hash IS NOT NULL AS \
            password_protected, r.moderated,
                    r.description, r.image_version, r.secret, r.name_style, r.topic_style, rr.role
             FROM room_roles rr JOIN rooms r ON r.id = rr.room_id
             WHERE rr.user_id = $1 AND r.owner_id <> $1
               AND ($3::text IS NULL OR r.id > $3)
             ORDER BY r.id LIMIT $2",
    )
    .bind(user_id)
    .bind(MEMBERSHIP_PAGE_SIZE as i64 + 1)
    .bind(after)
    .fetch_all(pool)
    .await?;
    let has_more = rows.len() > MEMBERSHIP_PAGE_SIZE;
    rows.truncate(MEMBERSHIP_PAGE_SIZE);
    // A further page exists only after a full one, whose last row is the cursor.
    let next_cursor = rows
        .last()
        .filter(|_| has_more)
        .map(|row| row.room.id.to_string());
    Ok(MembershipBatch {
        next_cursor,
        rows: rows.into_iter().map(|row| (row.room, row.role)).collect(),
    })
}

fn not_found() -> RoomApiError {
    (StatusCode::NOT_FOUND, "Room not found")
        .into_response()
        .into()
}

fn forbidden(message: &'static str) -> RoomApiError {
    (StatusCode::FORBIDDEN, message).into_response().into()
}

fn bad_request(message: &'static str) -> RoomApiError {
    (StatusCode::BAD_REQUEST, message).into_response().into()
}

fn private_headers() -> HeaderMap {
    let mut headers = HeaderMap::new();
    headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, no-store"),
    );
    headers
}

async fn caller(
    server: &SignalingServer,
    headers: &HeaderMap,
) -> Result<(Uuid, PgPool), RoomApiError> {
    let user = account::authenticated_principal(server, headers)
        .await
        .map_err(IntoResponse::into_response)?
        .user
        .as_uuid();
    let pool = server
        .db_pool()
        .ok_or_else(|| AuthError::NotConfigured.into_response())?
        .clone();
    Ok((user, pool))
}

/// The caller's role in the room, or a 404 when there is no such room.
async fn room_role(pool: &PgPool, room_id: &RoomId, user: Uuid) -> Result<Role, RoomApiError> {
    let owner: Option<Uuid> = sqlx::query_scalar("SELECT owner_id FROM rooms WHERE id = $1")
        .bind(room_id)
        .fetch_optional(pool)
        .await
        .map_err(room_database_error)?;
    let owner = owner.ok_or_else(not_found)?;
    roles::resolve_role(pool, room_id, Some(&user), &owner, true)
        .await
        .map_err(|error| RoomApiError::from(room_database_error(error)))
}

/// GET /api/rooms/:id/invites (Admin+)
pub(crate) async fn list(
    State(server): State<SignalingServer>,
    headers: HeaderMap,
    Path(room_id): Path<String>,
) -> Result<(HeaderMap, Json<Vec<RoomInvite>>), RoomApiError> {
    let _permit = acquire_room_api_request(&server)?;
    let (user, pool) = caller(&server, &headers).await?;
    let room_id = RoomId::new(room_id).map_err(|_| not_found())?;
    if room_role(&pool, &room_id, user).await? < Role::Admin {
        return Err(forbidden("Only room admins manage invitations"));
    }
    let invites = list_room_invites(&pool, &room_id)
        .await
        .map_err(room_database_error)?;
    Ok((private_headers(), Json(invites)))
}

/// POST /api/rooms/:id/invites (Admin+; a role below the caller's own)
pub(crate) async fn create(
    State(server): State<SignalingServer>,
    headers: HeaderMap,
    Path(room_id): Path<String>,
    Json(request): Json<CreateRoomInviteRequest>,
) -> Result<(HeaderMap, Json<CreatedRoomInvite>), RoomApiError> {
    let _permit = acquire_room_api_request(&server)?;
    let principal = account::authenticated_principal(&server, &headers)
        .await
        .map_err(IntoResponse::into_response)?;
    let pool = server
        .db_pool()
        .ok_or_else(|| AuthError::NotConfigured.into_response())?;
    let granting = request.role;
    if !matches!(granting, Role::Member | Role::Moderator | Role::Admin) {
        return Err(bad_request(
            "An invitation grants member, moderator or admin",
        ));
    }
    let uses = request.uses.unwrap_or(1);
    let days = request.days.unwrap_or(DEFAULT_INVITE_DAYS);
    if !(1..=MAX_INVITE_USES).contains(&uses) || !(1..=MAX_INVITE_DAYS).contains(&days) {
        return Err(bad_request("Uses must be 1–100 and validity 1–30 days"));
    }
    let room_id = RoomId::new(room_id).map_err(|_| not_found())?;
    let mut transaction = pool.begin().await.map_err(room_database_error)?;
    let (user, _) = crate::auth::sessions::lock_current_session(&mut transaction, &principal)
        .await
        .map_err(IntoResponse::into_response)?;
    let owner: Uuid = sqlx::query_scalar("SELECT owner_id FROM rooms WHERE id = $1 FOR SHARE")
        .bind(&room_id)
        .fetch_optional(&mut *transaction)
        .await
        .map_err(room_database_error)?
        .ok_or_else(not_found)?;
    let role = if owner == user {
        Role::Owner
    } else {
        sqlx::query_scalar("SELECT role FROM room_roles WHERE room_id=$1 AND user_id=$2 FOR SHARE")
            .bind(&room_id)
            .bind(user)
            .fetch_optional(&mut *transaction)
            .await
            .map_err(room_database_error)?
            .unwrap_or(Role::User)
    };
    if role < Role::Admin || !role.can_set_role(Role::User, granting) {
        return Err(forbidden(
            "Only room admins invite, and only to roles below their own",
        ));
    }
    let invite = insert_room_invite(&mut transaction, &room_id, granting, uses, days, user)
        .await
        .map_err(room_database_error)?
        .ok_or_else(|| {
            Response::from(
                (
                    StatusCode::CONFLICT,
                    "This room already has 20 unused invitations",
                )
                    .into_response(),
            )
        })?;
    crate::auth::sessions::ensure_locked_session_current(&mut transaction, &principal)
        .await
        .map_err(IntoResponse::into_response)?;
    transaction.commit().await.map_err(room_database_error)?;
    Ok((private_headers(), Json(invite)))
}

/// DELETE /api/rooms/:id/invites/:invite_id (Admin+)
pub(crate) async fn revoke(
    State(server): State<SignalingServer>,
    headers: HeaderMap,
    Path((room_id, invite_id)): Path<(String, Uuid)>,
) -> Result<StatusCode, RoomApiError> {
    let _permit = acquire_room_api_request(&server)?;
    let (user, pool) = caller(&server, &headers).await?;
    let room_id = RoomId::new(room_id).map_err(|_| not_found())?;
    if room_role(&pool, &room_id, user).await? < Role::Admin {
        return Err(forbidden("Only room admins manage invitations"));
    }
    if !revoke_room_invite(&pool, &room_id, invite_id)
        .await
        .map_err(room_database_error)?
    {
        return Err((StatusCode::NOT_FOUND, "Invite not found")
            .into_response()
            .into());
    }
    Ok(StatusCode::NO_CONTENT)
}

/// POST /api/rooms/invites/redeem — explicitly accept a body-only secret.
pub(crate) async fn redeem(
    State(server): State<SignalingServer>,
    headers: HeaderMap,
    Json(request): Json<InviteCodeRequest>,
) -> Result<(HeaderMap, Json<InviteRedemption>), RoomApiError> {
    let _permit = acquire_room_api_request(&server)?;
    let (user, pool) = caller(&server, &headers).await?;
    let code = invite_codes::normalize(request.code.expose_secret())
        .ok_or_else(|| bad_request("Invalid invite code"))?;
    let (room_id, display_name, role) = redeem_room_invite(&pool, &code, user)
        .await
        .map_err(room_database_error)?
        .ok_or_else(|| {
            Response::from(
                (
                    StatusCode::NOT_FOUND,
                    "This invitation is invalid, used up or expired",
                )
                    .into_response(),
            )
        })?;
    Ok((
        private_headers(),
        Json(InviteRedemption {
            room_id,
            display_name,
            role,
        }),
    ))
}

/// POST /api/rooms/invites/preview — inspect before explicit acceptance.
pub(crate) async fn preview(
    State(server): State<SignalingServer>,
    headers: HeaderMap,
    Json(request): Json<InviteCodeRequest>,
) -> Result<(HeaderMap, Json<InviteRedemption>), RoomApiError> {
    let _permit = acquire_room_api_request(&server)?;
    let (user, pool) = caller(&server, &headers).await?;
    let code = invite_codes::normalize(request.code.expose_secret())
        .ok_or_else(|| bad_request("Invalid invite code"))?;
    let (room_id, display_name, role) = preview_room_invite(&pool, &code, user)
        .await
        .map_err(room_database_error)?
        .ok_or_else(|| {
            RoomApiError::from(
                (
                    StatusCode::NOT_FOUND,
                    "This invitation is invalid, used up or expired",
                )
                    .into_response(),
            )
        })?;
    Ok((
        private_headers(),
        Json(InviteRedemption {
            room_id,
            display_name,
            role,
        }),
    ))
}

/// GET /api/rooms/memberships — rooms the account belongs to but does not own.
pub(crate) async fn list_memberships(
    State(server): State<SignalingServer>,
    headers: HeaderMap,
    Query(params): Query<MembershipParams>,
) -> Result<(HeaderMap, Json<MembershipPage>), RoomApiError> {
    let _permit = acquire_room_api_request(&server)?;
    let (user, pool) = caller(&server, &headers).await?;
    if params
        .after
        .as_deref()
        .is_some_and(|cursor| !settings::valid_room_id(cursor))
    {
        return Err(bad_request("Invalid membership cursor"));
    }
    let batch = memberships(&pool, user, params.after.as_deref())
        .await
        .map_err(room_database_error)?;
    Ok((
        private_headers(),
        Json(MembershipPage {
            next_cursor: batch.next_cursor,
            items: batch
                .rows
                .into_iter()
                .map(|(row, role)| MembershipItem {
                    room: room_list_item(&server, row),
                    role,
                })
                .collect(),
        }),
    ))
}

#[cfg(test)]
#[path = "invites_tests.rs"]
mod tests;
