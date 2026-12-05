//! Account-owned session management. Session ids are revocation handles, never
//! credentials; refresh secrets and their digests are never returned.

use super::{
    account::authenticated_principal,
    routes, session,
    types::{AuthError, Principal},
};
use crate::ids::UserId;
use crate::signaling::SignalingServer;
use axum::{
    Json,
    extract::{Path, State},
    http::{HeaderMap, StatusCode, header},
};
use chrono::{DateTime, Utc};
use serde::Serialize;
use sqlx::{PgPool, Postgres, Transaction};
use uuid::Uuid;

#[derive(Debug, Serialize, sqlx::FromRow)]
pub(crate) struct AccountSession {
    pub id: Uuid,
    pub current: bool,
    pub created_at: DateTime<Utc>,
    pub refreshed_at: DateTime<Utc>,
    pub expires_at: DateTime<Utc>,
}

async fn list_sessions(
    pool: &PgPool,
    principal: &Principal,
) -> Result<Vec<AccountSession>, AuthError> {
    sqlx::query_as(
        "SELECT id, id = $2 AS current, created_at,
                COALESCE(refresh_token_rotated_at, created_at) AS refreshed_at, expires_at
         FROM sessions WHERE user_id = $1 AND expires_at > clock_timestamp()
         ORDER BY (id = $2) DESC, created_at DESC, id LIMIT $3",
    )
    .bind(principal.user)
    .bind(principal.sid)
    .bind(session::MAX_ACTIVE_SESSIONS_PER_USER)
    .fetch_all(pool)
    .await
    .map_err(routes::database_error)
}

/// Recheck authorization under the same users-then-sessions locks used by login
/// and refresh. A revoked session cannot race a later session-management write.
pub(crate) async fn lock_current_session(
    transaction: &mut Transaction<'_, Postgres>,
    principal: &Principal,
) -> Result<(Uuid, String), AuthError> {
    let user = principal.user.as_uuid();
    let version: Option<i64> =
        sqlx::query_scalar("SELECT auth_version FROM users WHERE id = $1 FOR NO KEY UPDATE")
            .bind(user)
            .fetch_optional(&mut **transaction)
            .await
            .map_err(routes::database_error)?;
    if version != Some(principal.auth_version) {
        return Err(AuthError::InvalidToken);
    }
    let current: Option<String> = sqlx::query_scalar(
        "SELECT refresh_token_family_hash FROM sessions WHERE id = $1 AND user_id = $2
         AND expires_at > clock_timestamp() FOR UPDATE",
    )
    .bind(principal.sid)
    .bind(user)
    .fetch_optional(&mut **transaction)
    .await
    .map_err(routes::database_error)?;
    Ok((user, current.ok_or(AuthError::InvalidToken)?))
}

/// The session row is already locked. Its admission predicate may have been
/// evaluated before a lock wait, so use a fresh clock after the wait and before
/// committing an authorized operation.
pub(crate) async fn ensure_locked_session_current(
    transaction: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    principal: &Principal,
) -> Result<(), AuthError> {
    let live: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM sessions
         WHERE id=$1 AND user_id=$2 AND expires_at>clock_timestamp())",
    )
    .bind(principal.sid)
    .bind(principal.user)
    .fetch_one(&mut **transaction)
    .await
    .map_err(routes::database_error)?;
    if !live {
        return Err(AuthError::InvalidToken);
    }
    principal.ensure_unexpired()
}

async fn revoke_sessions(
    pool: &PgPool,
    principal: &Principal,
    target: Option<Uuid>,
    cookie: Option<&str>,
) -> Result<bool, AuthError> {
    let mut transaction = pool.begin().await.map_err(routes::database_error)?;
    let (user, family_hash) = lock_current_session(&mut transaction, principal).await?;
    // Another tab may have installed a newer cookie since this bearer was
    // issued. Revoke the requested session without clearing that other cookie.
    let revoking_current = target == Some(principal.sid);
    if revoking_current {
        // The caller's locked row will be gone at the final authority check.
        ensure_locked_session_current(&mut transaction, principal).await?;
    }
    let clear_cookie = revoking_current
        && cookie.and_then(session::refresh_family_hash).as_ref() == Some(&family_hash);
    if let Some(target) = target {
        // Missing and foreign handles have the same idempotent response.
        sqlx::query("DELETE FROM sessions WHERE user_id = $1 AND id = $2")
            .bind(user)
            .bind(target)
            .execute(&mut *transaction)
            .await
            .map_err(routes::database_error)?;
    } else {
        sqlx::query("DELETE FROM sessions WHERE user_id = $1 AND id <> $2")
            .bind(user)
            .bind(principal.sid)
            .execute(&mut *transaction)
            .await
            .map_err(routes::database_error)?;
    }
    if revoking_current {
        principal.ensure_unexpired()?;
    } else {
        ensure_locked_session_current(&mut transaction, principal).await?;
    }
    transaction.commit().await.map_err(routes::database_error)?;
    Ok(clear_cookie)
}

fn revoked(server: &SignalingServer, user: UserId, clear_cookie: bool) -> (HeaderMap, StatusCode) {
    server.room_manager().account_updates().revalidate(user);
    let headers = if clear_cookie {
        routes::clear_refresh_cookie_headers()
    } else {
        routes::no_store_headers()
    };
    (headers, StatusCode::NO_CONTENT)
}

/// A client may limit logout to its displayed session. The handle grants no authority.
fn expected_logout_session(headers: &HeaderMap) -> Result<Option<Uuid>, AuthError> {
    let mut values = headers.get_all("x-logout-session").iter();
    let Some(value) = values.next() else {
        return Ok(None);
    };
    if values.next().is_some() || value.as_bytes().len() != 36 {
        return Err(AuthError::InvalidInput("Invalid logout session"));
    }
    Uuid::try_parse_ascii(value.as_bytes())
        .map(Some)
        .map_err(|_| AuthError::InvalidInput("Invalid logout session"))
}

/// POST /api/auth/logout. An explicit bearer selects the session to end. A
/// cookie-only caller can end its own refresh family, including after rotation.
pub(crate) async fn logout(
    State(server): State<SignalingServer>,
    headers: HeaderMap,
) -> Result<(HeaderMap, StatusCode), AuthError> {
    let _permit = routes::acquire_auth_request(&server)?;
    let pool = server.db_pool().ok_or(AuthError::NotConfigured)?;
    let cookie = routes::refresh_token_from_headers(&headers);
    let expected = expected_logout_session(&headers)?;
    let (user, clear_cookie) = if headers.contains_key(header::AUTHORIZATION) {
        let principal = authenticated_principal(&server, &headers).await?;
        if expected.is_some_and(|expected| expected != principal.sid) {
            return Err(AuthError::SessionChanged);
        }
        let clear_cookie = revoke_sessions(pool, &principal, Some(principal.sid), cookie).await?;
        (principal.user, clear_cookie)
    } else {
        let cookie = cookie.ok_or(AuthError::MissingToken)?;
        let user = session::delete_session_by_token(pool, cookie, expected)
            .await?
            .ok_or(AuthError::InvalidToken)?;
        (user, true)
    };
    tracing::info!("Logout revoked session");
    Ok(revoked(&server, user, clear_cookie))
}

/// GET /api/auth/sessions: live sessions belonging to the caller, current first.
pub(crate) async fn list(
    State(server): State<SignalingServer>,
    headers: HeaderMap,
) -> Result<(HeaderMap, Json<Vec<AccountSession>>), AuthError> {
    let _permit = routes::acquire_auth_request(&server)?;
    let principal = authenticated_principal(&server, &headers).await?;
    let sessions = list_sessions(
        server.db_pool().ok_or(AuthError::NotConfigured)?,
        &principal,
    )
    .await?;
    Ok((routes::no_store_headers(), Json(sessions)))
}

/// DELETE /api/auth/sessions/{id}: revoke one of the caller's sessions. The
/// account's streams and sockets re-check at once; reconnect-grace validation
/// finds the deleted row at its next 5 s check.
pub(crate) async fn revoke(
    State(server): State<SignalingServer>,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
) -> Result<(HeaderMap, StatusCode), AuthError> {
    let _permit = routes::acquire_auth_request(&server)?;
    let principal = authenticated_principal(&server, &headers).await?;
    let clear_cookie = revoke_sessions(
        server.db_pool().ok_or(AuthError::NotConfigured)?,
        &principal,
        Some(id),
        routes::refresh_token_from_headers(&headers),
    )
    .await?;
    Ok(revoked(&server, principal.user, clear_cookie))
}

/// DELETE /api/auth/sessions/others: keep the calling session and revoke the rest.
pub(crate) async fn revoke_others(
    State(server): State<SignalingServer>,
    headers: HeaderMap,
) -> Result<(HeaderMap, StatusCode), AuthError> {
    let _permit = routes::acquire_auth_request(&server)?;
    let principal = authenticated_principal(&server, &headers).await?;
    revoke_sessions(
        server.db_pool().ok_or(AuthError::NotConfigured)?,
        &principal,
        None,
        None,
    )
    .await?;
    Ok(revoked(&server, principal.user, false))
}

#[cfg(test)]
#[path = "session_management_tests.rs"]
mod tests;
