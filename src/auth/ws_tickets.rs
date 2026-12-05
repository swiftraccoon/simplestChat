//! One-use WebSocket upgrade capabilities. Bearer access tokens stay in
//! authenticated HTTP requests and established signaling frames, never
//! handshake protocols.

use super::{
    access_tokens, account, routes,
    types::{AuthError, Principal},
};
use crate::secret::SecretString;
use crate::signaling::SignalingServer;
use crate::sync::Mutex;
use axum::{Json, extract::State, http::HeaderMap};
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use chrono::{DateTime, Utc};
use lru::LruCache;
use rand::{TryRng, rngs::SysRng};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    num::NonZeroUsize,
    time::{Duration, Instant},
};

#[cfg(test)]
#[path = "ws_tickets_property_tests.rs"]
mod property_tests;

/// Pending tickets per process; a zero would fail the build, since a constant
/// is evaluated at compile time.
const MAX_PENDING: NonZeroUsize = NonZeroUsize::new(10_000).unwrap();
const TICKET_TTL_SECONDS: u64 = 30;

struct Ticket {
    principal: Principal,
    deadline: Instant,
}

/// Bounded pending upgrades for this process. Successful consumption removes
/// the capability atomically before any database await. No raw secret is stored.
pub(crate) struct TicketStore {
    entries: Mutex<LruCache<[u8; 32], Ticket>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct TicketRequest {}

#[derive(Debug, Serialize)]
pub(crate) struct TicketResponse {
    ticket: SecretString,
    expires_in: u64,
}

fn key(ticket: &str) -> [u8; 32] {
    Sha256::digest(ticket.as_bytes()).into()
}

pub(crate) fn valid_shape(ticket: &str) -> bool {
    ticket.len() == 43
        && URL_SAFE_NO_PAD
            .decode(ticket)
            .is_ok_and(|bytes| bytes.len() == 32)
}

impl TicketStore {
    pub(crate) fn new() -> Self {
        Self::with_capacity(MAX_PENDING)
    }

    fn with_capacity(capacity: NonZeroUsize) -> Self {
        Self {
            entries: Mutex::new(LruCache::new(capacity)),
        }
    }

    fn issue(&self, principal: Principal) -> Result<TicketResponse, AuthError> {
        self.issue_at(principal, Instant::now(), Utc::now())
    }

    /// A ticket lives whole seconds within the token's remaining lifetime at
    /// `wall`, at most `TICKET_TTL_SECONDS`; less than one second left issues
    /// none.
    fn issue_at(
        &self,
        principal: Principal,
        now: Instant,
        wall: DateTime<Utc>,
    ) -> Result<TicketResponse, AuthError> {
        let expires_in = u64::try_from((principal.expires_at - wall).num_seconds())
            .unwrap_or(0)
            .min(TICKET_TTL_SECONDS);
        if expires_in == 0 {
            return Err(AuthError::TokenExpired);
        }
        let mut bytes = [0_u8; 32];
        SysRng
            .try_fill_bytes(&mut bytes)
            .map_err(|_| AuthError::ServiceBusy)?;
        let ticket = URL_SAFE_NO_PAD.encode(bytes);
        let mut entries = self.entries.lock();
        // Lifetimes can differ near token expiry, so retire every expired entry
        // only at capacity. Normal issuance and consumption remain O(1).
        if entries.len() == entries.cap().get() {
            let expired: Vec<_> = entries
                .iter()
                .filter(|(_, entry)| entry.deadline <= now)
                .map(|(key, _)| *key)
                .collect();
            for key in expired {
                entries.pop(&key);
            }
        }
        if entries.len() == entries.cap().get() {
            return Err(AuthError::ServiceBusy);
        }
        entries.put(
            key(&ticket),
            Ticket {
                principal,
                deadline: now + Duration::from_secs(expires_in),
            },
        );
        Ok(TicketResponse {
            ticket: ticket.into(),
            expires_in,
        })
    }

    fn take_at(&self, token: &str, now: Instant, wall: DateTime<Utc>) -> Result<Ticket, AuthError> {
        if !valid_shape(token) {
            return Err(AuthError::InvalidToken);
        }
        let ticket = self
            .entries
            .lock()
            .pop(&key(token))
            .ok_or(AuthError::InvalidToken)?;
        if ticket.deadline <= now || ticket.principal.expires_at <= wall {
            return Err(AuthError::InvalidToken);
        }
        Ok(ticket)
    }

    /// Validate session/account revocation again at use, not only at issuance:
    /// the ticket's principal must still name a live session of its account at
    /// the same version (`access_tokens::revalidate_principal`), so a refresh in
    /// another tab, which issues that tab its own token, does not spend it. An
    /// invalid or failed attempt still spends the one-use capability.
    pub(crate) async fn redeem(
        &self,
        pool: &sqlx::PgPool,
        token: &str,
    ) -> Result<Principal, AuthError> {
        let ticket = self.take_at(token, Instant::now(), Utc::now())?;
        access_tokens::revalidate_principal(pool, &ticket.principal).await?;
        if ticket.deadline <= Instant::now() || ticket.principal.expires_at <= Utc::now() {
            return Err(AuthError::InvalidToken);
        }
        Ok(ticket.principal)
    }
}

/// POST /api/auth/ws-ticket, Authorization: Bearer, JSON {}.
/// A ticket grants one upgrade for the already-authenticated session, never a
/// new login. HTTP origin/rate/body guards and operation admission wrap issuance.
pub(crate) async fn issue(
    State(server): State<SignalingServer>,
    headers: HeaderMap,
    Json(_request): Json<TicketRequest>,
) -> Result<(HeaderMap, Json<TicketResponse>), AuthError> {
    let _permit = routes::acquire_auth_request(&server)?;
    let principal = account::authenticated_principal(&server, &headers).await?;
    if !server.allow_auth_principal(principal.user) {
        return Err(AuthError::RateLimited);
    }
    let ticket = server.websocket_tickets().issue(principal)?;
    Ok((routes::no_store_headers(), Json(ticket)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ids::UserId;

    fn at(seconds: i64) -> DateTime<Utc> {
        DateTime::from_timestamp(seconds, 0).unwrap()
    }

    /// A principal whose token is valid until `expires_at` (Unix seconds).
    fn principal(expires_at: i64) -> Principal {
        Principal {
            user: UserId::random(),
            sid: uuid::Uuid::new_v4(),
            auth_version: 0,
            expires_at: at(expires_at),
        }
    }

    #[test]
    fn tickets_are_one_use_bounded_and_expire_without_extending_the_token() {
        let store = TicketStore::with_capacity(NonZeroUsize::new(2).unwrap());
        let now = Instant::now();
        let identity = principal(1900);
        let first = store.issue_at(identity.clone(), now, at(1000)).unwrap();
        assert!(valid_shape(first.ticket.expose_secret()));
        assert_eq!(first.expires_in, 30);
        let mut near_expiry = identity.clone();
        near_expiry.expires_at = at(1004);
        let second = store.issue_at(near_expiry, now, at(1000)).unwrap();
        assert_eq!(second.expires_in, 4);
        assert!(matches!(
            store.issue_at(identity.clone(), now, at(1000)),
            Err(AuthError::ServiceBusy)
        ));
        assert!(
            store
                .take_at(
                    second.ticket.expose_secret(),
                    now + Duration::from_secs(4),
                    at(1004)
                )
                .is_err()
        );
        let third = store.issue_at(identity.clone(), now, at(1000)).unwrap();
        let used = store
            .take_at(first.ticket.expose_secret(), now, at(1000))
            .unwrap();
        assert_eq!(used.principal, identity);
        assert!(
            store
                .take_at(first.ticket.expose_secret(), now, at(1000))
                .is_err()
        );
        assert!(
            store
                .take_at(
                    third.ticket.expose_secret(),
                    now + Duration::from_secs(30),
                    at(1030)
                )
                .is_err()
        );
    }

    #[test]
    fn less_than_a_whole_second_of_token_lifetime_issues_no_ticket() {
        let store = TicketStore::with_capacity(NonZeroUsize::MIN);
        let mut identity = principal(1001);
        identity.expires_at -= chrono::TimeDelta::milliseconds(1);
        assert!(matches!(
            store.issue_at(identity, Instant::now(), at(1000)),
            Err(AuthError::TokenExpired)
        ));
        assert!(store.entries.lock().is_empty());
    }

    #[test]
    fn issued_tickets_serialize_in_full_and_redact_their_debug_output() {
        let store = TicketStore::with_capacity(NonZeroUsize::MIN);
        let issued = store
            .issue_at(principal(1900), Instant::now(), at(1000))
            .unwrap();
        let wire = serde_json::to_value(&issued).unwrap();
        let ticket = wire["ticket"].as_str().unwrap_or_default();
        assert!(valid_shape(ticket), "the response carries the whole ticket");
        let debug = format!("{issued:?}");
        assert!(!debug.contains(ticket), "debug output shows the ticket");
        assert!(
            debug.contains("REDACTED"),
            "debug output does not mark the ticket as redacted"
        );
    }

    #[test]
    fn capacity_reclaims_expired_tickets_and_concurrent_consumers_have_one_winner() {
        let store = std::sync::Arc::new(TicketStore::with_capacity(NonZeroUsize::MIN));
        let now = Instant::now();
        store.issue_at(principal(1900), now, at(1000)).unwrap();
        let ticket = store
            .issue_at(principal(1930), now + Duration::from_secs(30), at(1030))
            .unwrap();
        let winners = std::thread::scope(|scope| {
            let handles: Vec<_> = (0..8)
                .map(|_| {
                    scope.spawn(|| {
                        store
                            .take_at(
                                ticket.ticket.expose_secret(),
                                now + Duration::from_secs(30),
                                at(1030),
                            )
                            .is_ok()
                    })
                })
                .collect();
            handles
                .into_iter()
                .map(|handle| handle.join().unwrap())
                .filter(|won| *won)
                .count()
        });
        assert_eq!(winners, 1);
        assert!(store.entries.lock().is_empty());
    }

    #[tokio::test]
    #[ignore = "requires TEST_DATABASE_URL pointing to a migrated disposable PostgreSQL database"]
    async fn database_tickets_recheck_logout_account_version_and_session_binding() {
        use super::super::session;
        let pool =
            sqlx::PgPool::connect(&std::env::var("TEST_DATABASE_URL").expect("TEST_DATABASE_URL"))
                .await
                .unwrap();
        let user = uuid::Uuid::new_v4();
        sqlx::query("INSERT INTO users(id,email,display_name) VALUES($1,$2,'Ticket test')")
            .bind(user)
            .bind(format!("{user}@tickets.invalid"))
            .execute(&pool)
            .await
            .unwrap();
        let store = TicketStore::new();
        let mut identities = Vec::new();
        for _ in 0..2 {
            let refresh = session::generate_refresh_token().unwrap();
            let mut transaction = pool.begin().await.unwrap();
            let sid = session::create_session_with(&mut transaction, &user, &refresh)
                .await
                .unwrap()
                .id;
            transaction.commit().await.unwrap();
            let identity = access_tokens::fixtures::principal(&pool, sid).await;
            identities.push((identity, refresh));
        }
        let first = store.issue(identities[0].0.clone()).unwrap();
        let second = store.issue(identities[1].0.clone()).unwrap();
        session::delete_session_by_token(&pool, &identities[0].1.raw, None)
            .await
            .unwrap();
        assert!(
            store
                .redeem(&pool, first.ticket.expose_secret())
                .await
                .is_err(),
            "logout after issuance invalidates ticket"
        );
        assert_eq!(
            store
                .redeem(&pool, second.ticket.expose_secret())
                .await
                .unwrap()
                .sid,
            identities[1].0.sid
        );
        assert!(
            store
                .redeem(&pool, second.ticket.expose_secret())
                .await
                .is_err(),
            "one-use even with live session"
        );
        // Another tab's token for the same session does not spend this one.
        let refreshed = store.issue(identities[1].0.clone()).unwrap();
        access_tokens::fixtures::issue(&pool, identities[1].0.sid).await;
        assert_eq!(
            store
                .redeem(&pool, refreshed.ticket.expose_secret())
                .await
                .unwrap()
                .sid,
            identities[1].0.sid
        );
        let changed = store.issue(identities[1].0.clone()).unwrap();
        sqlx::query("UPDATE users SET auth_version=auth_version+1 WHERE id=$1")
            .bind(user)
            .execute(&pool)
            .await
            .unwrap();
        assert!(
            store
                .redeem(&pool, changed.ticket.expose_secret())
                .await
                .is_err(),
            "credential revocation after issuance invalidates ticket"
        );
        sqlx::query("DELETE FROM users WHERE id=$1")
            .bind(user)
            .execute(&pool)
            .await
            .unwrap();
    }
}
