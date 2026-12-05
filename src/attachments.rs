//! Bounded account uploads. Bytes stay in the existing database/backup boundary;
//! access follows the live or durable message, never knowledge of a file UUID.
use crate::ids::{ParticipantId, RoomId};
use crate::room::refusal::{Refusal, RoomError};
use crate::secret::SecretString;
use crate::{
    auth::{
        access_tokens,
        account::authenticated_principal,
        routes,
        sessions::lock_current_session,
        types::{AuthError, Principal},
    },
    signaling::{SignalingServer, protocol::ChatAttachment},
};
use aws_lc_rs::hmac;
use axum::{
    Json,
    body::{Body, Bytes, to_bytes},
    extract::{Path, Request, State},
    http::{HeaderMap, HeaderValue, StatusCode},
};
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use chrono::{DateTime, Utc};
use rand::{TryRng, rngs::SysRng};
use serde::{Deserialize, Serialize};
use sqlx::{PgConnection, PgPool};
use std::collections::HashSet;
use std::sync::{Arc, LazyLock};
use tokio::sync::{Semaphore, mpsc};
use uuid::Uuid;

pub(crate) const MAX_FILE_BYTES: usize = 5 * 1024 * 1024;
pub(crate) const MAX_MESSAGE_FILES: usize = 4;
const ACCOUNT_BYTES: i64 = 64 * 1024 * 1024;
const TOTAL_BYTES: i64 = 1024 * 1024 * 1024;
const ACCOUNT_FILES: i64 = 1000;
const TOTAL_FILES: i64 = 20000;
/// Key of the PostgreSQL advisory lock that `store_upload` holds for its
/// transaction while it reads and reserves the shared attachment quota (bytes
/// and files, per account and server-wide), so concurrent uploads from any
/// accounts cannot both pass the same quota check.
const ATTACHMENT_QUOTA_LOCK_KEY: i64 = 7_219_647_820_751_042;
static UPLOADS: Semaphore = Semaphore::const_new(4);
static DOWNLOADS: LazyLock<Arc<Semaphore>> = LazyLock::new(|| Arc::new(Semaphore::new(4)));
/// Accounts with an upload in flight. An account uploads one file at a time,
/// so it never holds more than one of the four `UPLOADS` permits.
static ACCOUNT_UPLOADS: LazyLock<crate::sync::Mutex<HashSet<Uuid>>> =
    LazyLock::new(|| crate::sync::Mutex::new(HashSet::new()));
/// HMAC-SHA256 key for attachment grants: `grant_access` signs a 30-second
/// grant for one attachment, room, account session and media session, and
/// `allowed` verifies it. A grant
/// travels as `base64url(payload) "." base64url(tag)`, both unpadded, where the
/// payload is the grant's JSON and the tag its HMAC-SHA256 under this key.
/// `SignalingServer::new` draws the key from the OS once and keeps it in memory
/// only, so grants do not survive a restart and no other server process
/// accepts them. The type has no `Debug`, so the key cannot reach a log or
/// debug output.
#[derive(Clone)]
pub(crate) struct GrantKey([u8; 32]);

impl GrantKey {
    /// A fresh key from the operating system's randomness, or the error when
    /// the OS cannot supply it, which stops the server from starting.
    pub(crate) fn generate() -> Result<Self, rand::rngs::SysError> {
        let mut key = [0; 32];
        SysRng.try_fill_bytes(&mut key)?;
        Ok(Self(key))
    }

    fn hmac(&self) -> hmac::Key {
        hmac::Key::new(hmac::HMAC_SHA256, &self.0)
    }

    /// `grant` as a token. Fails only when the grant cannot be serialized.
    fn sign(&self, grant: &Grant) -> serde_json::Result<SecretString> {
        let payload = serde_json::to_vec(grant)?;
        let tag = hmac::sign(&self.hmac(), &payload);
        Ok(format!(
            "{}.{}",
            URL_SAFE_NO_PAD.encode(&payload),
            URL_SAFE_NO_PAD.encode(tag)
        )
        .into())
    }

    /// The grant in `token`, provided this key signed it, it names
    /// `attachment_id` and its expiry is later than `now`. The checks run in
    /// this order, and the first that fails gives the refusal: the length
    /// bound, before any decoding; one `.` between two segments that are each
    /// the canonical unpadded base64url of their bytes, the tag 32 bytes long;
    /// the tag, compared in constant time over the exact payload bytes; and
    /// only then the payload's JSON, its expiry and its attachment.
    fn verify(
        &self,
        token: &str,
        attachment_id: Uuid,
        now: DateTime<Utc>,
    ) -> Result<Grant, GrantRefusal> {
        if token.len() > MAX_GRANT_BYTES {
            return Err(GrantRefusal::Oversized);
        }
        let (payload, tag) = token.split_once('.').ok_or(GrantRefusal::Malformed)?;
        let (Ok(payload), Ok(tag)) = (URL_SAFE_NO_PAD.decode(payload), URL_SAFE_NO_PAD.decode(tag))
        else {
            return Err(GrantRefusal::Malformed);
        };
        if tag.len() != hmac::HMAC_SHA256.tag_len() {
            return Err(GrantRefusal::Malformed);
        }
        hmac::verify(&self.hmac(), &payload, &tag).map_err(|_| GrantRefusal::Forged)?;
        let grant: Grant = serde_json::from_slice(&payload).map_err(|_| GrantRefusal::Malformed)?;
        if !grant.unexpired_at(now) {
            return Err(GrantRefusal::Expired);
        }
        if grant.attachment_id != attachment_id {
            return Err(GrantRefusal::OtherAttachment);
        }
        Ok(grant)
    }
}

/// The longest token `GrantKey::sign` can produce, which `GrantKey::verify`
/// enforces before decoding anything. The largest payload contains
/// four UUIDs of 36 characters, a room identifier of at most `MAX_ROOM_ID_LEN`
/// (128) bytes that JSON never escapes, an account version of at most 20
/// characters (`i64::MIN`) and two timestamps of at most 33 (chrono's year
/// limits, with nanoseconds) come to 479 bytes with the field names and
/// punctuation, which is 639 characters of unpadded base64url; the `.` and the
/// 43 characters of the 32-byte tag follow.
const MAX_GRANT_BYTES: usize = 683;

/// Why `GrantKey::verify` refused a token. Only a current, authentic grant
/// for a different file yields an authorization refusal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum GrantRefusal {
    /// Longer than any grant the server issues; nothing was decoded.
    Oversized,
    /// Not one `.` between two canonical unpadded base64url segments, a tag
    /// that is not 32 bytes, or an authentic payload that is not a grant.
    Malformed,
    /// The tag is not this key's tag over the payload.
    Forged,
    /// The grant's expiry has passed.
    Expired,
    /// The grant names another attachment.
    OtherAttachment,
}

fn missing_attachment() -> Refusal {
    Refusal::NotFound("Attachment unavailable".into())
}

fn unavailable() -> AuthError {
    AuthError::Refused(missing_attachment())
}

pub(crate) fn valid_ids(ids: &[Uuid]) -> bool {
    ids.len() <= MAX_MESSAGE_FILES && ids.iter().enumerate().all(|(i, id)| !ids[..i].contains(id))
}

fn filename(encoded: &str) -> Result<String, AuthError> {
    if encoded.len() > 344 {
        return Err(AuthError::InvalidInput("File name is too long"));
    }
    let bytes = URL_SAFE_NO_PAD
        .decode(encoded)
        .map_err(|_| AuthError::InvalidInput("Invalid file name"))?;
    if bytes.len() > 255 {
        return Err(AuthError::InvalidInput("File name is too long"));
    }
    let name =
        std::str::from_utf8(&bytes).map_err(|_| AuthError::InvalidInput("Invalid file name"))?;
    let name = name
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or("")
        .chars()
        .filter(|c| c.is_alphanumeric() || matches!(c, ' ' | '.' | '-' | '_'))
        .take(120)
        .collect::<String>();
    let name = name.trim_matches([' ', '.']);
    Ok(if name.is_empty() {
        "file".into()
    } else {
        name.into()
    })
}

/// Whether a PNG declares an `acTL` chunk, which makes it an animation
/// (APNG). The walk reads each chunk header (length and type) from offset 8
/// and skips the chunk's data and CRC. It answers true at an `acTL` header
/// even when that chunk's body runs past the end, failing closed so the file
/// is served as a download, and false at `IEND`, at a header that does not
/// fit, or at any other chunk whose body would run past the end. The bytes
/// `acTL` inside another chunk's data never count.
fn png_is_animated(bytes: &[u8]) -> bool {
    let mut offset: usize = 8;
    while let Some(header) = offset.checked_add(8).and_then(|end| bytes.get(offset..end)) {
        let (length, kind) = header.split_at(4);
        if kind == b"acTL" {
            return true;
        }
        if kind == b"IEND" {
            return false;
        }
        let Some(next) = <[u8; 4]>::try_from(length)
            .ok()
            .and_then(|length| usize::try_from(u32::from_be_bytes(length)).ok())
            .and_then(|length| offset.checked_add(12)?.checked_add(length))
            .filter(|&next| next <= bytes.len())
        else {
            return false;
        };
        offset = next;
    }
    false
}

fn content_type(bytes: &[u8]) -> &'static str {
    for mime in ["image/png", "image/jpeg", "image/webp"] {
        if mime == "image/png" && png_is_animated(bytes) {
            continue;
        }
        if crate::auth::account::image_dimensions(mime, bytes).is_some_and(|(width, height)| {
            width > 0
                && height > 0
                && width <= 4096
                && height <= 4096
                && u64::from(width) * u64::from(height) <= 16_000_000
        }) {
            return mime;
        }
    }
    "application/octet-stream"
}

async fn store_upload(
    pool: &PgPool,
    principal: &Principal,
    name: String,
    data: Vec<u8>,
) -> Result<ChatAttachment, AuthError> {
    if data.is_empty() || data.len() > MAX_FILE_BYTES {
        return Err(AuthError::InvalidInput(
            "Files must contain 1 byte to 5 MiB",
        ));
    }
    let mut tx = pool.begin().await.map_err(routes::database_error)?;
    let (owner, _) = lock_current_session(&mut tx, principal).await?;
    // A single bounded quota reservation serializes uploads across accounts.
    // Expired bytes count until physically deleted, keeping the disk cap honest.
    sqlx::query("SELECT pg_advisory_xact_lock($1)")
        .bind(ATTACHMENT_QUOTA_LOCK_KEY)
        .execute(&mut *tx)
        .await
        .map_err(routes::database_error)?;
    let (total, owned, count, owned_count): (i64, i64, i64, i64) = sqlx::query_as(
        "SELECT COALESCE(sum(size),0)::bigint,COALESCE(sum(size) FILTER(WHERE owner_id=$1),\
            0)::bigint,
         count(*),count(*) FILTER(WHERE owner_id=$1) FROM attachments",
    )
    .bind(owner)
    .fetch_one(&mut *tx)
    .await
    .map_err(routes::database_error)?;
    let size = data.len() as i64;
    if owned + size > ACCOUNT_BYTES || owned_count >= ACCOUNT_FILES {
        return Err(AuthError::InvalidInput(
            "Your attachment storage is full (64 MiB or 1,000 files)",
        ));
    }
    if total + size > TOTAL_BYTES || count >= TOTAL_FILES {
        return Err(AuthError::InvalidInput(
            "Server attachment storage is full; try again later",
        ));
    }
    let metadata = ChatAttachment {
        id: Uuid::new_v4(),
        name,
        content_type: content_type(&data).into(),
        size,
    };
    sqlx::query(
        "INSERT INTO attachments(id,owner_id,name,content_type,size,data) \
        VALUES($1,$2,$3,$4,$5,$6)",
    )
    .bind(metadata.id)
    .bind(owner)
    .bind(&metadata.name)
    .bind(&metadata.content_type)
    .bind(size)
    .bind(data)
    .execute(&mut *tx)
    .await
    .map_err(routes::database_error)?;
    tx.commit().await.map_err(routes::database_error)?;
    Ok(metadata)
}

/// An account's one upload in flight, held until the upload handler returns.
/// Dropping it frees the account, including when the client goes away
/// mid-body and the request's future is dropped.
struct AccountUploadSlot(Uuid);

impl Drop for AccountUploadSlot {
    fn drop(&mut self) {
        ACCOUNT_UPLOADS.lock().remove(&self.0);
    }
}

/// Reserve the upload slot of `account_id`, or refuse with `RateLimited`
/// (429) while another upload from the same account is in flight.
fn reserve_account_upload(account_id: Uuid) -> Result<AccountUploadSlot, AuthError> {
    if ACCOUNT_UPLOADS.lock().insert(account_id) {
        Ok(AccountUploadSlot(account_id))
    } else {
        Err(AuthError::RateLimited)
    }
}

pub(crate) async fn upload(
    State(server): State<SignalingServer>,
    request: Request,
) -> Result<(HeaderMap, Json<ChatAttachment>), AuthError> {
    // Authenticate before admission: a refused request spends neither the
    // account's upload slot nor one of the four upload permits.
    let _permit = routes::acquire_account_request(&server)?;
    let principal = authenticated_principal(&server, request.headers()).await?;
    let _account_upload = reserve_account_upload(principal.user.as_uuid())?;
    let _upload = UPLOADS.try_acquire().map_err(|_| AuthError::ServiceBusy)?;
    let name = filename(
        request
            .headers()
            .get("x-file-name")
            .and_then(|value| value.to_str().ok())
            .ok_or(AuthError::InvalidInput("File name is required"))?,
    )?;
    let data = tokio::time::timeout(
        std::time::Duration::from_secs(60),
        to_bytes(request.into_body(), MAX_FILE_BYTES),
    )
    .await
    .map_err(|_| AuthError::InvalidInput("Upload timed out"))?
    .map_err(|_| AuthError::InvalidInput("File exceeds the 5 MiB limit"))?;
    let metadata = store_upload(
        server.db_pool().ok_or(AuthError::NotConfigured)?,
        &principal,
        name,
        data.to_vec(),
    )
    .await?;
    Ok((routes::no_store_headers(), Json(metadata)))
}

pub(crate) async fn delete_pending(
    State(server): State<SignalingServer>,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
) -> Result<(HeaderMap, StatusCode), AuthError> {
    let _permit = routes::acquire_account_request(&server)?;
    let principal = authenticated_principal(&server, &headers).await?;
    let mut tx = server
        .db_pool()
        .ok_or(AuthError::NotConfigured)?
        .begin()
        .await
        .map_err(routes::database_error)?;
    let (owner, _) = lock_current_session(&mut tx, &principal).await?;
    sqlx::query(
        "DELETE FROM attachments WHERE id=$1 AND owner_id=$2 AND message_id IS NULL \
        AND ephemeral_message_id IS NULL",
    )
    .bind(id)
    .bind(owner)
    .execute(&mut *tx)
    .await
    .map_err(routes::database_error)?;
    tx.commit().await.map_err(routes::database_error)?;
    Ok((routes::no_store_headers(), StatusCode::NO_CONTENT))
}

pub(crate) async fn pending_metadata(
    connection: &mut PgConnection,
    owner: Uuid,
    ids: &[Uuid],
) -> Result<Vec<ChatAttachment>, RoomError> {
    if !valid_ids(ids) {
        return Err(missing_attachment().into());
    }
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let metadata: Vec<ChatAttachment> = sqlx::query_as(
        "SELECT id,name,content_type,size \
        FROM attachments WHERE id=ANY($1) AND owner_id=$2
        AND message_id IS NULL AND ephemeral_message_id IS NULL \
        AND expires_at>clock_timestamp() ORDER BY id FOR UPDATE",
    )
    .bind(ids)
    .bind(owner)
    .fetch_all(&mut *connection)
    .await?;
    if metadata.len() != ids.len() {
        return Err(missing_attachment().into());
    }
    Ok(ids
        .iter()
        .filter_map(|id| metadata.iter().find(|file| file.id == *id).cloned())
        .collect())
}

pub(crate) async fn bind_durable(
    connection: &mut PgConnection,
    ids: &[Uuid],
    message: Uuid,
    room: Option<&str>,
    expires: DateTime<Utc>,
) -> Result<(), RoomError> {
    if ids.is_empty() {
        return Ok(());
    }
    let changed = sqlx::query(
        "UPDATE attachments SET message_id=$2,room_id=$3,expires_at=$4 \
        WHERE id=ANY($1) AND message_id IS NULL AND ephemeral_message_id IS NULL",
    )
    .bind(ids)
    .bind(message)
    .bind(room)
    .bind(expires)
    .execute(&mut *connection)
    .await?
    .rows_affected();
    if changed != ids.len() as u64 {
        return Err(missing_attachment().into());
    }
    Ok(())
}

pub(crate) async fn bind_ephemeral(
    pool: &PgPool,
    owner: Uuid,
    ids: &[Uuid],
    message: Uuid,
    room: &str,
) -> Result<Vec<ChatAttachment>, RoomError> {
    let mut tx = pool.begin().await?;
    let metadata = pending_metadata(&mut tx, owner, ids).await?;
    sqlx::query(
        "UPDATE attachments SET ephemeral_message_id=$2,room_id=$3,\
        expires_at=now()+interval '24 hours' WHERE id=ANY($1)",
    )
    .bind(ids)
    .bind(message)
    .bind(room)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(metadata)
}

/// What a grant authorizes, as its token's payload carries it: one
/// attachment, for one participant's media session in one room, with the
/// viewer's current account principal, until `exp`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Grant {
    /// The instant the grant stops authorizing downloads: the `expires_at`
    /// that `grant_access` returns with the token.
    exp: DateTime<Utc>,
    attachment_id: Uuid,
    room_id: RoomId,
    media_session: Uuid,
    account: Principal,
}

impl Grant {
    fn unexpired_at(&self, now: DateTime<Utc>) -> bool {
        now < self.exp && now < self.account.expires_at
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct AttachmentAccess {
    pub token: SecretString,
    pub expires_at: DateTime<Utc>,
}

#[derive(sqlx::FromRow)]
pub(crate) struct AttachmentLocation {
    pub(crate) owner_id: Uuid,
    pub(crate) message_id: Option<Uuid>,
    pub(crate) ephemeral_message_id: Option<Uuid>,
    pub(crate) room_id: Option<String>,
}

async fn location(pool: &PgPool, id: Uuid) -> Result<AttachmentLocation, AuthError> {
    sqlx::query_as(
        "SELECT a.owner_id,a.message_id,a.ephemeral_message_id,m.room_id \
        FROM attachments a LEFT JOIN chat_messages m ON m.id=a.message_id
        WHERE a.id=$1 AND a.expires_at>clock_timestamp() AND (a.message_id IS NULL OR \
        (m.expires_at>clock_timestamp() AND m.body->>'removedAt' IS NULL))",
    )
    .bind(id)
    .fetch_optional(pool)
    .await
    .map_err(routes::database_error)?
    .ok_or_else(unavailable)
}

pub(crate) async fn grant_access(
    key: &GrantKey,
    manager: &crate::room::RoomManager,
    pool: &PgPool,
    room_id: &RoomId,
    expected_sender: &mpsc::Sender<crate::OutboundJson>,
    principal: &Principal,
    attachment_id: Uuid,
) -> Result<AttachmentAccess, AuthError> {
    validate_account(pool, principal).await?;
    let location = location(pool, attachment_id).await?;
    let session = manager
        .attachment_grant_context(
            room_id,
            &ParticipantId::from(principal.user.as_uuid()),
            Some(expected_sender),
            None,
            attachment_id,
            &location,
        )
        .await
        .ok_or_else(unavailable)?;
    principal.ensure_unexpired()?;
    let expires_at = (Utc::now() + chrono::Duration::seconds(30)).min(principal.expires_at);
    let grant = Grant {
        exp: expires_at,
        attachment_id,
        room_id: room_id.clone(),
        media_session: session,
        account: principal.clone(),
    };
    let token = key.sign(&grant).map_err(|_| unavailable())?;
    Ok(AttachmentAccess { token, expires_at })
}

/// The grant's account must still hold its live session at the same version,
/// and its token must not have expired.
async fn validate_account(pool: &PgPool, principal: &Principal) -> Result<(), AuthError> {
    access_tokens::revalidate_principal(pool, principal).await?;
    principal.ensure_unexpired()
}

async fn allowed(
    server: &SignalingServer,
    headers: &HeaderMap,
    id: Uuid,
) -> Result<crate::metrics::AttachmentDownloadScope, AuthError> {
    use crate::metrics::AttachmentDownloadScope;
    let pool = server.db_pool().ok_or(AuthError::NotConfigured)?;
    if let Some(token) = headers
        .get("authorization")
        .and_then(|header| header.to_str().ok())
        .and_then(|header| header.strip_prefix("Attachment "))
    {
        let grant = server
            .attachment_grant_key()
            .verify(token, id, Utc::now())
            .map_err(|reason| match reason {
                GrantRefusal::OtherAttachment => unavailable(),
                _ => AuthError::InvalidToken,
            })?;
        validate_account(pool, &grant.account).await?;
        let location = location(pool, id).await?;
        server
            .room_manager()
            .attachment_grant_context(
                &grant.room_id,
                &ParticipantId::from(grant.account.user.as_uuid()),
                None,
                Some(grant.media_session),
                id,
                &location,
            )
            .await
            .ok_or_else(unavailable)?;
        if !grant.unexpired_at(Utc::now()) {
            return Err(AuthError::TokenExpired);
        }
        return Ok(AttachmentDownloadScope::Room);
    }
    let principal = authenticated_principal(server, headers).await?;
    let pending: bool = sqlx::query_scalar(
        "SELECT a.message_id IS NULL FROM attachments a LEFT \
        JOIN chat_messages m ON m.id=a.message_id
        WHERE a.id=$1 AND a.expires_at>clock_timestamp() AND ((a.owner_id=$2 \
        AND a.message_id IS NULL AND a.ephemeral_message_id IS NULL)
        OR (m.recipient_account IS NOT NULL AND (m.sender_account=$2 OR m.recipient_account=$2) \
        AND m.expires_at>clock_timestamp() AND m.body->>'removedAt' IS NULL))",
    )
    .bind(id)
    .bind(principal.user)
    .fetch_optional(pool)
    .await
    .map_err(routes::database_error)?
    .ok_or_else(unavailable)?;
    principal.ensure_unexpired()?;
    Ok(if pending {
        AttachmentDownloadScope::PendingUpload
    } else {
        AttachmentDownloadScope::PrivateMessage
    })
}

/// The `Content-Disposition` value for a stored attachment name: a quoted
/// ASCII fallback (ASCII letters and digits, space, `.`, `-` and `_` kept,
/// anything else `_`) and the exact UTF-8 name as RFC 8187 `filename*`.
fn content_disposition(disposition: &str, name: &str) -> Result<HeaderValue, AuthError> {
    use std::fmt::Write as _;
    let ascii: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, ' ' | '.' | '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .collect();
    // RFC 8187 keeps attr-char as is and percent-encodes every other byte.
    let mut encoded = String::with_capacity(name.len() * 3);
    for byte in name.bytes() {
        if byte.is_ascii_alphanumeric() || b"!#$&+-.^_`|~".contains(&byte) {
            encoded.push(char::from(byte));
        } else {
            let _ = write!(encoded, "%{byte:02X}");
        }
    }
    HeaderValue::from_str(&format!(
        "{disposition}; filename=\"{ascii}\"; filename*=UTF-8''{encoded}"
    ))
    .map_err(|_| unavailable())
}

pub(crate) async fn download(
    State(server): State<SignalingServer>,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
) -> Result<(HeaderMap, Body), AuthError> {
    // Authorize before admission: a refused request never takes one of the
    // four download permits. The permit then travels with the streamed body.
    let _permit = routes::acquire_account_request(&server)?;
    allowed(&server, &headers, id).await?;
    let download = DOWNLOADS
        .clone()
        .try_acquire_owned()
        .map_err(|_| AuthError::ServiceBusy)?;
    let pool = server.db_pool().ok_or(AuthError::NotConfigured)?;
    let (name, content_type, data): (String, String, Vec<u8>) = sqlx::query_as(
        "SELECT name,content_type,data FROM attachments WHERE id=$1 \
        AND expires_at>clock_timestamp()",
    )
    .bind(id)
    .fetch_optional(pool)
    .await
    .map_err(routes::database_error)?
    .ok_or_else(unavailable)?;
    // Recheck membership and message visibility after the bounded byte read.
    let scope = allowed(&server, &headers, id).await?;
    let mut response = routes::no_store_headers();
    response.insert(
        "content-type",
        HeaderValue::from_str(&content_type).map_err(|_| unavailable())?,
    );
    response.insert(
        "x-content-type-options",
        HeaderValue::from_static("nosniff"),
    );
    response.insert(
        "content-security-policy",
        HeaderValue::from_static("default-src 'none'; sandbox"),
    );
    let disposition = if content_type.starts_with("image/") {
        "inline"
    } else {
        "attachment"
    };
    response.insert(
        "content-disposition",
        content_disposition(disposition, &name)?,
    );
    response.insert("content-length", HeaderValue::from(data.len()));
    let body = futures_util::stream::unfold(
        (Bytes::from(data), download),
        |(mut remaining, permit)| async move {
            if remaining.is_empty() {
                None
            } else {
                let chunk = remaining.split_to(remaining.len().min(64 * 1024));
                Some((
                    Ok::<_, std::convert::Infallible>(chunk),
                    (remaining, permit),
                ))
            }
        },
    );
    server.record_attachment_download(scope);
    Ok((response, Body::from_stream(body)))
}

pub(crate) async fn cleanup(pool: &PgPool) -> Result<u64, RoomError> {
    Ok(sqlx::query(
        "DELETE FROM attachments WHERE expires_at <= now() AND id IN (
             SELECT id FROM attachments WHERE expires_at <= now()
             ORDER BY expires_at, id LIMIT 1000 FOR UPDATE SKIP LOCKED)",
    )
    .execute(pool)
    .await?
    .rows_affected())
}

#[cfg(test)]
#[path = "attachments_tests.rs"]
mod tests;
