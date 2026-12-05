use crate::ids::UserId;
use crate::secret::SecretString;
use axum::{
    Json,
    http::{HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

#[derive(Debug)]
pub(crate) enum AuthError {
    InvalidInput(&'static str),
    /// A room operation refused the request; the refusal carries the status and text.
    Refused(crate::room::refusal::Refusal),
    InvalidCredentials,
    InvalidPasskey,
    EmailAlreadyExists,
    UserNotFound,
    InvalidToken,
    SessionChanged,
    MissingToken,
    TokenExpired,
    RateLimited,
    /// Failed sign-ins have earned this client a wait, in whole seconds.
    TooManyFailures(u64),
    /// Registration is closed to strangers; a live invite code opens it.
    InviteRequired,
    InviteNotFound,
    ServiceBusy,
    /// The durable preference change committed, but some live rooms remain unsynchronized.
    PreferencesSynchronizationFailed,
    RegistrationDisabled,
    DatabaseError(String),
    WebAuthnError(String),
    NotConfigured,
}

impl IntoResponse for AuthError {
    fn into_response(self) -> Response {
        // The response carries a fixed phrase; the detail stays in the server log.
        match &self {
            AuthError::DatabaseError(detail) => {
                tracing::warn!(%detail, "Account request failed on the database");
            }
            AuthError::WebAuthnError(detail) => {
                tracing::debug!(%detail, "WebAuthn ceremony rejected");
            }
            _ => {}
        }
        let retry_after = match &self {
            AuthError::ServiceBusy => Some(1),
            AuthError::PreferencesSynchronizationFailed => Some(1),
            AuthError::TooManyFailures(seconds) => Some(*seconds),
            _ => None,
        };
        let wait_message = match &self {
            AuthError::TooManyFailures(seconds) => Some(format!(
                "Too many failed attempts; try again in {seconds} s"
            )),
            _ => None,
        };
        let (status, message) = match self {
            AuthError::InvalidInput(message) => (StatusCode::BAD_REQUEST, message),
            AuthError::Refused(refusal) => {
                return (
                    refusal.status(),
                    Json(serde_json::json!({ "error": refusal.message() })),
                )
                    .into_response();
            }
            AuthError::TooManyFailures(_) => {
                (StatusCode::TOO_MANY_REQUESTS, "Too many failed attempts")
            }
            AuthError::InvalidCredentials => {
                (StatusCode::UNAUTHORIZED, "Invalid email or password")
            }
            AuthError::InvalidPasskey => (StatusCode::UNAUTHORIZED, "Passkey sign-in failed"),
            AuthError::EmailAlreadyExists => (StatusCode::CONFLICT, "Email already registered"),
            AuthError::UserNotFound => (StatusCode::NOT_FOUND, "User not found"),
            AuthError::InvalidToken => (StatusCode::UNAUTHORIZED, "Invalid token"),
            AuthError::SessionChanged => (StatusCode::CONFLICT, "The browser session has changed"),
            AuthError::MissingToken => (StatusCode::UNAUTHORIZED, "Missing authorization"),
            AuthError::TokenExpired => (StatusCode::UNAUTHORIZED, "Token expired"),
            AuthError::RateLimited => (StatusCode::TOO_MANY_REQUESTS, "Too many attempts"),
            AuthError::ServiceBusy => (StatusCode::SERVICE_UNAVAILABLE, "Service busy"),
            AuthError::PreferencesSynchronizationFailed => (
                StatusCode::SERVICE_UNAVAILABLE,
                "Preferences were saved, but active rooms could not be updated. Retry to \
                    synchronize them.",
            ),
            AuthError::RegistrationDisabled => (StatusCode::FORBIDDEN, "Registration is disabled"),
            AuthError::InviteRequired => (
                StatusCode::FORBIDDEN,
                "Registration is by invitation; enter an invite code",
            ),
            AuthError::InviteNotFound => (StatusCode::NOT_FOUND, "Invite not found"),
            AuthError::DatabaseError(_) => (StatusCode::INTERNAL_SERVER_ERROR, "Database error"),
            AuthError::WebAuthnError(_) => (StatusCode::BAD_REQUEST, "WebAuthn error"),
            AuthError::NotConfigured => (
                StatusCode::SERVICE_UNAVAILABLE,
                "Authentication not configured",
            ),
        };
        let message = wait_message.unwrap_or_else(|| message.to_owned());
        let mut response = (status, Json(serde_json::json!({ "error": message }))).into_response();
        if let Some(seconds) = retry_after
            && let Ok(value) = HeaderValue::from_str(&seconds.to_string())
        {
            response.headers_mut().insert(header::RETRY_AFTER, value);
        }
        response
    }
}

#[derive(Debug, Deserialize)]
pub(crate) struct RegisterRequest {
    pub email: String,
    pub password: SecretString,
    pub display_name: String,
    /// A registration invitation; required while registration is closed.
    #[serde(default)]
    pub invite_code: Option<SecretString>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct LoginRequest {
    pub email: String,
    pub password: SecretString,
}

#[derive(Debug, Serialize)]
pub(crate) struct AuthResponse {
    /// An opaque access token for `Authorization: Bearer`; clients never read
    /// anything from it.
    pub token: SecretString,
    /// Public handle for conditionally ending this session after the bearer expires.
    pub session_id: uuid::Uuid,
    /// When the token stops being accepted; refresh before then.
    pub expires_at: DateTime<Utc>,
    pub user: UserInfo,
}

#[derive(Debug, Serialize, Clone)]
pub(crate) struct UserInfo {
    pub id: String,
    pub email: String,
    pub display_name: String,
}

/// Whom an access token speaks for, as `access_tokens::validate_access_token`
/// resolved it; never the token itself. Attachment grants carry it inside
/// their signed payload, hence the serde derives.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Principal {
    pub user: UserId,
    /// The session the token belongs to: ending it refuses the token.
    pub sid: uuid::Uuid,
    /// The account version the token was issued at; a credential change
    /// advances the account past it.
    pub auth_version: i64,
    /// When the token stops being accepted.
    pub expires_at: DateTime<Utc>,
}

impl Principal {
    /// Refuses a principal whose token has expired since it was accepted, for
    /// work that began while it was valid and must not finish after.
    pub(crate) fn ensure_unexpired(&self) -> Result<(), AuthError> {
        if self.expires_at <= Utc::now() {
            Err(AuthError::TokenExpired)
        } else {
            Ok(())
        }
    }
}

#[cfg(test)]
#[path = "types_tests.rs"]
mod tests;
