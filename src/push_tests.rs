use super::*;
use crate::signaling::fixtures::bearer;
use aws_lc_rs::signature::{ECDSA_P256_SHA256_FIXED, UnparsedPublicKey};
use axum::response::IntoResponse;
use sqlx::{
    Connection as _, PgConnection,
    postgres::{PgConnectOptions, PgPoolOptions},
};
use std::str::FromStr;

#[test]
fn notification_endpoints_require_known_https_services_without_credentials_or_fragments() {
    for endpoint in [
        "https://fcm.googleapis.com/fcm/send/opaque-token",
        "https://updates.push.services.mozilla.com/wpush/v2/opaque-token",
        "https://web.push.apple.com/opaque-token",
        "https://wns2-sg2p.notify.windows.com/w/?token=opaque",
    ] {
        assert!(endpoint_url(endpoint).is_ok(), "{endpoint}");
    }
    for endpoint in [
        "http://fcm.googleapis.com/fcm/send/test",
        "https://127.0.0.1/push",
        "https://[::1]/push",
        "https://localhost/push",
        "https://fcm.googleapis.com.evil.invalid/push",
        "https://notify.windows.com.evil.invalid/push",
        "https://evilnotify.windows.com/push",
        "https://notify.windows.com/push",
        "https://user:secret@fcm.googleapis.com/push",
        "https://fcm.googleapis.com:8443/push",
        "https://fcm.googleapis.com/push#secret",
        "https://fcm.googleapis.com/",
        "https://fcm.googleapis.com/push\n",
        "file:///private/push",
    ] {
        assert!(endpoint_url(endpoint).is_err(), "{endpoint}");
    }
    assert!(endpoint_url(&format!("https://fcm.googleapis.com/{}", "x".repeat(2048))).is_err());
}

/// A VAPID key over a freshly generated P-256 key's PKCS#8 document, read the
/// way `load_key` reads the stored one.
fn generated_key() -> VapidKey {
    let pair = EcdsaKeyPair::generate(&ECDSA_P256_SHA256_FIXED_SIGNING).unwrap();
    VapidKey::from_private(pair.to_pkcs8v1().unwrap().as_ref()).unwrap()
}

/// The authorization `key` gives a delivery to an endpoint whose path holds a
/// private token, naming `subject` as the contact.
fn authorization(key: &VapidKey, subject: Option<&str>) -> String {
    let endpoint =
        endpoint_url("https://fcm.googleapis.com/fcm/send/private-endpoint-token").unwrap();
    key.authorization(&endpoint, subject).unwrap()
}

/// The JWS segments and the public key of a `vapid t=<JWS>,k=<key>` value.
fn token_parts(authorization: &str) -> (Vec<&str>, &str) {
    let (token, public) = authorization
        .strip_prefix("vapid t=")
        .unwrap()
        .split_once(",k=")
        .unwrap();
    (token.split('.').collect(), public)
}

/// An authorization is `vapid t=<JWS>,k=<key>` (RFC 8292). `k` is the key
/// pair's public part, the uncompressed P-256 point; the JWS is three
/// unpadded base64url segments, and its signature is the 64-byte r||s form
/// that ES256 requires (RFC 7518 section 3.4) and verifies under that public
/// part through `UnparsedPublicKey`. The signature covers only its own
/// claims, and an invalid stored key is refused.
#[test]
fn vapid_tokens_are_valid_es256_jws() {
    let key = generated_key();
    let signed = authorization(&key, Some("https://the.research.clinic"));
    let (segments, public) = token_parts(&signed);
    let point = key.pair.public_key().as_ref();
    assert_eq!(public, key.public);
    assert_eq!(URL_SAFE_NO_PAD.decode(public).unwrap(), point);
    assert_eq!(point.len(), 65);
    assert_eq!(point[0], 4, "VAPID uses an uncompressed P-256 point");
    assert_eq!(segments.len(), 3);
    let decoded: Vec<Vec<u8>> = segments
        .iter()
        .map(|segment| URL_SAFE_NO_PAD.decode(segment).unwrap())
        .collect();
    let signature = &decoded[2];
    assert_eq!(signature.len(), 64, "ES256 signs with the fixed r||s form");
    let verifier = UnparsedPublicKey::new(&ECDSA_P256_SHA256_FIXED, point);
    verifier
        .verify(
            format!("{}.{}", segments[0], segments[1]).as_bytes(),
            signature,
        )
        .unwrap();
    let unsigned = authorization(&key, None);
    let (other, _) = token_parts(&unsigned);
    assert!(
        verifier
            .verify(
                format!("{}.{}", segments[0], other[1]).as_bytes(),
                signature
            )
            .is_err(),
        "the signature does not cover other claims"
    );
    assert!(VapidKey::from_private(&[0; 80]).is_err());
}

/// The JWS header is exactly `{"typ":"JWT","alg":"ES256"}`, and the claims are
/// exactly the push service's origin as `aud`, an expiry an hour ahead and,
/// when given, the contact as `sub`: nothing of the endpoint's path.
#[test]
fn vapid_header_and_claims_decode_to_the_expected_json() {
    let key = generated_key();
    for subject in [Some("https://the.research.clinic"), None] {
        let before = Utc::now().timestamp();
        let signed = authorization(&key, subject);
        let after = Utc::now().timestamp();
        let (segments, _) = token_parts(&signed);
        assert_eq!(
            URL_SAFE_NO_PAD.decode(segments[0]).unwrap(),
            br#"{"typ":"JWT","alg":"ES256"}"#
        );
        let claims: serde_json::Value =
            serde_json::from_slice(&URL_SAFE_NO_PAD.decode(segments[1]).unwrap()).unwrap();
        let expiry = claims["exp"].as_i64().unwrap();
        assert!((before + 3600..=after + 3600).contains(&expiry));
        let mut expected =
            serde_json::json!({ "aud": "https://fcm.googleapis.com", "exp": expiry });
        if let Some(subject) = subject {
            expected["sub"] = subject.into();
        }
        assert_eq!(claims, expected);
    }
}

#[test]
fn notification_provider_results_separate_expiry_retry_and_permanent_rejection() {
    for code in [200, 201, 202, 204] {
        assert_eq!(delivery_status(code), Delivery::Accepted);
    }
    for code in [404, 410] {
        assert_eq!(delivery_status(code), Delivery::Expired);
    }
    for code in [408, 429, 500, 503] {
        assert_eq!(delivery_status(code), Delivery::Retry);
    }
    for code in [301, 307, 400, 401, 403] {
        assert_eq!(delivery_status(code), Delivery::Rejected);
    }
}

/// The disposable integration server may have its real queue worker running.
/// A dedicated test schema keeps endpoints invisible to that worker. A session
/// advisory lock serializes this fixture across tests without dynamic SQL.
struct IsolatedPushDatabase {
    admin: PgConnection,
    pool: PgPool,
}
impl IsolatedPushDatabase {
    async fn new() -> Self {
        let url = std::env::var("TEST_DATABASE_URL").expect("TEST_DATABASE_URL");
        let options = PgConnectOptions::from_str(&url).unwrap();
        assert!(
            matches!(options.get_host(), "127.0.0.1" | "::1" | "localhost")
                && options
                    .get_database()
                    .is_some_and(|name| name.ends_with("_test")),
            "Notification database tests require a loopback database ending in _test",
        );
        let mut admin = PgConnection::connect_with(&options).await.unwrap();
        // Keep this dedicated connection alive until the schema is removed; a
        // pool connection could return the session lock to an unrelated caller.
        sqlx::query("SELECT pg_advisory_lock(7219647820751041)")
            .execute(&mut admin)
            .await
            .unwrap();
        // Refuse a pre-existing schema rather than deleting an unknown owner's data.
        sqlx::raw_sql("CREATE SCHEMA push_test;
            CREATE TABLE push_test.users (LIKE public.users INCLUDING ALL);
            CREATE TABLE push_test.sessions (LIKE public.sessions INCLUDING ALL);
            CREATE TABLE push_test.session_access_tokens (LIKE public.session_access_tokens INCLUDING ALL);
            CREATE TABLE push_test.chat_messages (LIKE public.chat_messages INCLUDING ALL);
            CREATE TABLE push_test.chat_read_cursors (LIKE public.chat_read_cursors INCLUDING ALL);
            CREATE TABLE push_test.push_keys (LIKE public.push_keys INCLUDING ALL);
            CREATE TABLE push_test.account_notification_preferences (LIKE public.account_notification_preferences INCLUDING ALL);
            CREATE TABLE push_test.conversation_notification_preferences (LIKE public.conversation_notification_preferences INCLUDING ALL);
            CREATE TABLE push_test.push_subscriptions (LIKE public.push_subscriptions INCLUDING ALL);")
            .execute(&mut admin).await.unwrap();
        let options = options.options([("search_path", "push_test")]);
        let pool = PgPoolOptions::new()
            .max_connections(4)
            .connect_with(options)
            .await
            .unwrap();
        // LIKE copies no foreign keys; ending a session must still remove both.
        sqlx::raw_sql(
            "ALTER TABLE push_subscriptions
                 ADD FOREIGN KEY(session_id) REFERENCES sessions(id) ON DELETE CASCADE;
             ALTER TABLE session_access_tokens
                 ADD FOREIGN KEY(session_id) REFERENCES sessions(id) ON DELETE CASCADE;",
        )
        .execute(&pool)
        .await
        .unwrap();
        Self { admin, pool }
    }
    async fn close(mut self) {
        self.pool.close().await;
        sqlx::query("DROP SCHEMA push_test CASCADE")
            .execute(&mut self.admin)
            .await
            .unwrap();
        sqlx::query("SELECT pg_advisory_unlock(7219647820751041)")
            .execute(&mut self.admin)
            .await
            .unwrap();
        self.admin.close().await.unwrap();
    }
    async fn user(&self) -> Uuid {
        sqlx::query_scalar(
            "INSERT INTO users(email,display_name) VALUES($1,'Push tester') RETURNING id",
        )
        .bind(format!("{}@push.invalid", Uuid::new_v4()))
        .fetch_one(&self.pool)
        .await
        .unwrap()
    }
    async fn session(&self, user: Uuid) -> Principal {
        let refresh = crate::auth::session::generate_refresh_token().unwrap();
        let sid = crate::auth::session::create_session(&self.pool, &user, &refresh)
            .await
            .unwrap();
        crate::auth::access_tokens::fixtures::principal(&self.pool, sid).await
    }
    async fn incoming(&self, user: Uuid) -> (Uuid, String) {
        let id = Uuid::new_v4();
        let sender = Uuid::new_v4();
        let conversation = format!("pm:{sender}:{user}");
        sqlx::query("INSERT INTO chat_messages(id,conversation,sender_account,recipient_account,sender_session,client_message_id,sent_at,expires_at,body)
            VALUES($1,$2,$3,$4,$3,$1::text,now(),now()+interval '90 days',jsonb_build_object('revision',0))")
            .bind(id).bind(&conversation).bind(sender).bind(user).execute(&self.pool).await.unwrap();
        (id, conversation)
    }
    async fn due(&self) {
        sqlx::query("UPDATE push_subscriptions SET next_attempt_at=now()-interval '1 second'")
            .execute(&self.pool)
            .await
            .unwrap();
    }
}

#[tokio::test]
#[ignore = "requires a migrated disposable TEST_DATABASE_URL"]
async fn database_notifications_keep_key_identity_and_require_current_owned_sessions() {
    let db = IsolatedPushDatabase::new().await;
    let first_key = load_key(&db.pool).await.unwrap();
    let reloaded_key = load_key(&db.pool).await.unwrap();
    assert_eq!(first_key.public, reloaded_key.public);
    let user = db.user().await;
    let foreign = db.user().await;
    let first = db.session(user).await;
    let second = db.session(user).await;
    let other = db.session(foreign).await;
    let endpoint = "https://fcm.googleapis.com/fcm/send/isolated-subscription";
    save_subscription(&db.pool, &first, endpoint).await.unwrap();
    assert!(save_subscription(&db.pool, &other, endpoint).await.is_err());
    save_subscription(&db.pool, &second, endpoint)
        .await
        .unwrap();
    let active: Uuid = sqlx::query_scalar("SELECT session_id FROM push_subscriptions")
        .fetch_one(&db.pool)
        .await
        .unwrap();
    assert_eq!(active, second.sid);
    delete_subscription(&db.pool, &first).await.unwrap();
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM push_subscriptions")
        .fetch_one(&db.pool)
        .await
        .unwrap();
    assert_eq!(
        count, 1,
        "an older session cannot unsubscribe its replacement"
    );
    sqlx::query("DELETE FROM sessions WHERE id=$1")
        .bind(second.sid)
        .execute(&db.pool)
        .await
        .unwrap();
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM push_subscriptions")
        .fetch_one(&db.pool)
        .await
        .unwrap();
    assert_eq!(
        count, 0,
        "session revocation cascades to browser subscriptions"
    );
    assert!(matches!(
        save_subscription(&db.pool, &second, endpoint).await,
        Err(AuthError::InvalidToken)
    ));
    sqlx::query("UPDATE users SET auth_version=auth_version+1 WHERE id=$1")
        .bind(user)
        .execute(&db.pool)
        .await
        .unwrap();
    assert!(matches!(
        save_subscription(&db.pool, &first, endpoint).await,
        Err(AuthError::InvalidToken)
    ));
    db.close().await;
}

/// After startup a status request answers from the key loaded then: with the
/// key table dropped, a signed-in session still receives that public key, so
/// the request read nothing from `push_keys`.
#[tokio::test]
#[ignore = "requires a migrated disposable TEST_DATABASE_URL"]
async fn push_status_does_not_touch_the_key_table() {
    let db = IsolatedPushDatabase::new().await;
    let signer = PushSigner::load(&db.pool).await.unwrap();
    let server = crate::signaling::fixtures::account_server(db.pool.clone())
        .await
        .with_push_signer(signer.clone());
    let principal = db.session(db.user().await).await;
    sqlx::query("DROP TABLE push_keys")
        .execute(&db.pool)
        .await
        .unwrap();
    let (_, Json(answer)) = status(State(server), bearer(&db.pool, principal.sid).await)
        .await
        .unwrap();
    assert_eq!(answer.public_key, signer.public_key());
    assert!(!answer.enabled);
    db.close().await;
}

/// run_server's wiring: on a fresh database, `start` creates the one signing
/// key, starts the worker and returns the server with the key attached, so a
/// signed-in session's status request answers 200 with the stored key.
#[tokio::test]
#[ignore = "requires a migrated disposable TEST_DATABASE_URL"]
async fn push_start_attaches_the_key_it_creates() {
    let db = IsolatedPushDatabase::new().await;
    let keys = "SELECT count(*) FROM push_keys";
    let before: i64 = sqlx::query_scalar(keys).fetch_one(&db.pool).await.unwrap();
    assert_eq!(before, 0);
    let server = crate::signaling::fixtures::account_server(db.pool.clone()).await;
    let drain = server.room_manager().drain_signal();
    let mut workers = tokio::task::JoinSet::new();
    let server = start(&db.pool, server, &mut workers).await.unwrap();
    let after: i64 = sqlx::query_scalar(keys).fetch_one(&db.pool).await.unwrap();
    assert_eq!(after, 1, "the start created the signing key");
    let stored = load_key(&db.pool).await.unwrap();
    let principal = db.session(db.user().await).await;
    let response = status(State(server), bearer(&db.pool, principal.sid).await)
        .await
        .into_response();
    assert_eq!(response.status(), StatusCode::OK);
    let body: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(response.into_body(), 4096)
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(body["publicKey"], stored.public.as_str());
    assert_eq!(body["enabled"], false);
    drain.begin_draining();
    crate::shutdown::drain_database_workers(&mut workers, Duration::from_secs(5))
        .await
        .unwrap();
    db.close().await;
}

#[tokio::test]
#[ignore = "requires a migrated disposable TEST_DATABASE_URL"]
async fn drain_finishes_an_admitted_notification_before_closing_the_pool() {
    let db = IsolatedPushDatabase::new().await;
    let principal = db.session(db.user().await).await;
    save_subscription(
        &db.pool,
        &principal,
        "https://fcm.googleapis.com/fcm/send/fixture",
    )
    .await
    .unwrap();
    // Without an unread message the delivery needs no network. Hold its
    // completion update after it has claimed the subscription.
    enqueue(&db.pool, principal.user.as_uuid()).await;
    db.due().await;
    sqlx::raw_sql(
        "CREATE FUNCTION hold_completion() RETURNS trigger LANGUAGE plpgsql AS $$
         BEGIN PERFORM pg_advisory_xact_lock(7219647820751042); RETURN NEW; END; $$;
         CREATE TRIGGER hold_completion BEFORE UPDATE OF pending_since ON push_subscriptions
         FOR EACH ROW EXECUTE FUNCTION hold_completion();",
    )
    .execute(&db.pool)
    .await
    .unwrap();
    let mut blocker = db.pool.begin().await.unwrap();
    sqlx::query("SELECT pg_advisory_xact_lock(7219647820751042)")
        .execute(&mut *blocker)
        .await
        .unwrap();
    let server = crate::signaling::fixtures::account_server(db.pool.clone()).await;
    let drain = server.room_manager().drain_signal();
    let mut workers = tokio::task::JoinSet::new();
    let _server = start(&db.pool, server, &mut workers).await.unwrap();
    tokio::time::timeout(Duration::from_secs(4), async {
        loop {
            let waiting: bool = sqlx::query_scalar(
                "SELECT EXISTS(SELECT 1 FROM pg_stat_activity WHERE datname=current_database()
                 AND query LIKE 'UPDATE push_subscriptions SET pending_since=CASE%'
                 AND wait_event_type='Lock')",
            )
            .fetch_one(&db.pool)
            .await
            .unwrap();
            if waiting {
                break;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    drain.begin_draining();
    let joined = crate::shutdown::drain_database_workers(&mut workers, Duration::from_secs(4));
    tokio::pin!(joined);
    assert!(futures_util::poll!(&mut joined).is_pending());
    blocker.rollback().await.unwrap();
    joined.await.unwrap();
    let settled: bool =
        sqlx::query_scalar("SELECT pending_since IS NULL AND attempts=0 FROM push_subscriptions")
            .fetch_one(&db.pool)
            .await
            .unwrap();
    assert!(settled);
    // A later worker that was still trying to claim when drain started
    // leaves the next notification due, without spending a delivery attempt.
    enqueue(&db.pool, principal.user.as_uuid()).await;
    db.due().await;
    let drain = crate::shutdown::DrainSignal::default();
    let mut blocker = db.pool.begin().await.unwrap();
    sqlx::query("LOCK TABLE push_subscriptions IN ACCESS EXCLUSIVE MODE")
        .execute(&mut *blocker)
        .await
        .unwrap();
    let claim = tokio::spawn({
        let pool = db.pool.clone();
        let drain = drain.clone();
        async move { claim_pending(&pool, &drain).await.unwrap() }
    });
    tokio::time::timeout(Duration::from_secs(4), async {
        loop {
            let waiting: bool = sqlx::query_scalar(
                "SELECT EXISTS(SELECT 1 FROM pg_stat_activity WHERE datname=current_database()
                 AND query LIKE 'WITH due AS (SELECT id FROM push_subscriptions%'
                 AND wait_event_type='Lock')",
            )
            .fetch_one(&db.pool)
            .await
            .unwrap();
            if waiting {
                break;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    drain.begin_draining();
    blocker.rollback().await.unwrap();
    assert!(claim.await.unwrap().is_empty());
    let due: bool = sqlx::query_scalar(
        "SELECT attempts=0 AND pending_since IS NOT NULL AND next_attempt_at<=now()
         FROM push_subscriptions",
    )
    .fetch_one(&db.pool)
    .await
    .unwrap();
    assert!(due);
    db.close().await;
}

#[tokio::test]
#[ignore = "requires a migrated disposable TEST_DATABASE_URL"]
async fn database_notifications_coalesce_pending_generations_and_suppress_read_revoked_or_expired()
{
    let db = IsolatedPushDatabase::new().await;
    let user = db.user().await;
    let principal = db.session(user).await;
    save_subscription(
        &db.pool,
        &principal,
        "https://updates.push.services.mozilla.com/wpush/v2/isolated-queue",
    )
    .await
    .unwrap();
    let (message, conversation) = db.incoming(user).await;
    enqueue(&db.pool, user).await;
    enqueue(&db.pool, user).await;
    assert!(
        claim_pending(&db.pool, &crate::shutdown::DrainSignal::default())
            .await
            .unwrap()
            .is_empty(),
        "coalescing delay is respected"
    );
    db.due().await;
    let pending = claim_pending(&db.pool, &crate::shutdown::DrainSignal::default())
        .await
        .unwrap()
        .pop()
        .unwrap();
    assert_eq!(pending.generation, 2);
    assert_eq!(pending.attempts, 1);
    assert!(
        claim_pending(&db.pool, &crate::shutdown::DrainSignal::default())
            .await
            .unwrap()
            .is_empty(),
        "claimed entries cannot be claimed twice immediately"
    );
    assert!(still_unread(&db.pool, &pending).await.unwrap());
    enqueue(&db.pool, user).await;
    finish_delivery(&db.pool, &pending, Delivery::Accepted)
        .await
        .unwrap();
    let has_pending: bool =
        sqlx::query_scalar("SELECT pending_since IS NOT NULL FROM push_subscriptions")
            .fetch_one(&db.pool)
            .await
            .unwrap();
    assert!(
        has_pending,
        "a message arriving during delivery owns a newer generation"
    );
    db.due().await;
    let pending = claim_pending(&db.pool, &crate::shutdown::DrainSignal::default())
        .await
        .unwrap()
        .pop()
        .unwrap();
    assert_eq!(pending.generation, 3);
    sqlx::query(
        "INSERT INTO chat_read_cursors(user_id,conversation,message_id,sent_at,expires_at)
        SELECT $1,$2,id,sent_at,expires_at FROM chat_messages WHERE id=$3",
    )
    .bind(user)
    .bind(&conversation)
    .bind(message)
    .execute(&db.pool)
    .await
    .unwrap();
    assert!(
        !still_unread(&db.pool, &pending).await.unwrap(),
        "reading before delivery suppresses the notification"
    );
    sqlx::query("UPDATE chat_read_cursors SET expires_at=now()-interval '1 second'")
        .execute(&db.pool)
        .await
        .unwrap();
    assert!(
        still_unread(&db.pool, &pending).await.unwrap(),
        "expired markers cannot suppress new retained unread data"
    );
    sqlx::query(
        "UPDATE chat_messages SET body=body || jsonb_build_object('removedAt',now()::text)",
    )
    .execute(&db.pool)
    .await
    .unwrap();
    assert!(!still_unread(&db.pool, &pending).await.unwrap());
    sqlx::query("UPDATE chat_messages SET body=body - 'removedAt'")
        .execute(&db.pool)
        .await
        .unwrap();
    sqlx::query("UPDATE push_subscriptions SET pending_since=now()-interval '2 hours'")
        .execute(&db.pool)
        .await
        .unwrap();
    assert!(
        !still_unread(&db.pool, &pending).await.unwrap(),
        "stale notification work expires"
    );
    sqlx::query("UPDATE push_subscriptions SET pending_since=now()")
        .execute(&db.pool)
        .await
        .unwrap();
    sqlx::query("UPDATE users SET auth_version=auth_version+1 WHERE id=$1")
        .bind(user)
        .execute(&db.pool)
        .await
        .unwrap();
    assert!(
        !still_unread(&db.pool, &pending).await.unwrap(),
        "credential revocation suppresses pending work"
    );
    finish_delivery(&db.pool, &pending, Delivery::Accepted)
        .await
        .unwrap();
    let has_pending: bool =
        sqlx::query_scalar("SELECT pending_since IS NOT NULL FROM push_subscriptions")
            .fetch_one(&db.pool)
            .await
            .unwrap();
    assert!(!has_pending);
    db.close().await;
}

#[tokio::test]
#[ignore = "requires a migrated disposable TEST_DATABASE_URL"]
async fn database_notifications_bound_retries_and_remove_expired_endpoints() {
    let db = IsolatedPushDatabase::new().await;
    let user = db.user().await;
    let principal = db.session(user).await;
    save_subscription(
        &db.pool,
        &principal,
        "https://web.push.apple.com/isolated-retries",
    )
    .await
    .unwrap();
    enqueue(&db.pool, user).await;
    for attempt in 1..=5 {
        db.due().await;
        let pending = claim_pending(&db.pool, &crate::shutdown::DrainSignal::default())
            .await
            .unwrap()
            .pop()
            .unwrap();
        assert_eq!(pending.attempts, attempt);
        finish_delivery(&db.pool, &pending, Delivery::Retry)
            .await
            .unwrap();
        let (has_pending, delay): (bool, f64) = sqlx::query_as("SELECT pending_since IS NOT NULL,extract(epoch FROM next_attempt_at-now())::double precision FROM push_subscriptions")
            .fetch_one(&db.pool).await.unwrap();
        assert_eq!(has_pending, attempt < 5);
        assert!(delay > 0.0);
        if attempt < 5 {
            assert!(delay > (30 * (1 << attempt)) as f64 - 5.0);
        }
    }
    enqueue(&db.pool, user).await;
    db.due().await;
    let pending = claim_pending(&db.pool, &crate::shutdown::DrainSignal::default())
        .await
        .unwrap()
        .pop()
        .unwrap();
    finish_delivery(&db.pool, &pending, Delivery::Expired)
        .await
        .unwrap();
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM push_subscriptions")
        .fetch_one(&db.pool)
        .await
        .unwrap();
    assert_eq!(count, 0);
    db.close().await;
}

#[tokio::test]
#[ignore = "requires a migrated disposable TEST_DATABASE_URL"]
async fn database_notifications_obey_account_and_peer_policy_without_advancing_unread() {
    let db = IsolatedPushDatabase::new().await;
    let user = db.user().await;
    let principal = db.session(user).await;
    save_subscription(
        &db.pool,
        &principal,
        "https://web.push.apple.com/isolated-policy",
    )
    .await
    .unwrap();
    let (message, _) = db.incoming(user).await;
    let sender: Uuid = sqlx::query_scalar("SELECT sender_account FROM chat_messages WHERE id=$1")
        .bind(message)
        .fetch_one(&db.pool)
        .await
        .unwrap();
    enqueue(&db.pool, user).await;
    db.due().await;
    let pending = claim_pending(&db.pool, &crate::shutdown::DrainSignal::default())
        .await
        .unwrap()
        .pop()
        .unwrap();
    assert!(still_unread(&db.pool, &pending).await.unwrap());
    sqlx::query(
        "INSERT INTO account_notification_preferences(user_id,private_messages) VALUES($1,FALSE)",
    )
    .bind(user)
    .execute(&db.pool)
    .await
    .unwrap();
    assert!(!still_unread(&db.pool, &pending).await.unwrap());
    sqlx::query(
        "UPDATE account_notification_preferences SET private_messages=TRUE WHERE user_id=$1",
    )
    .bind(user)
    .execute(&db.pool)
    .await
    .unwrap();
    sqlx::query("INSERT INTO conversation_notification_preferences(user_id,peer_id,muted) VALUES($1,$2,TRUE)").bind(user).bind(sender).execute(&db.pool).await.unwrap();
    assert!(!still_unread(&db.pool, &pending).await.unwrap());
    sqlx::query("UPDATE conversation_notification_preferences SET muted=FALSE,snoozed_until=now()+interval '1 hour'").execute(&db.pool).await.unwrap();
    assert!(!still_unread(&db.pool, &pending).await.unwrap());
    let after = Utc::now() + chrono::Duration::hours(2);
    assert!(still_unread_at(&db.pool, &pending, after).await.unwrap());
    sqlx::query(
        "UPDATE conversation_notification_preferences SET snoozed_until=now()-interval '1 second'",
    )
    .execute(&db.pool)
    .await
    .unwrap();
    sqlx::query(
        "UPDATE users SET preferences=jsonb_build_object('allowPrivateMessages',FALSE) WHERE id=$1",
    )
    .bind(user)
    .execute(&db.pool)
    .await
    .unwrap();
    assert!(!still_unread(&db.pool, &pending).await.unwrap());
    sqlx::query("UPDATE users SET preferences=jsonb_build_object('ignored',jsonb_build_array(jsonb_build_object('id',$2::text,'name','Muted peer'))) WHERE id=$1")
        .bind(user).bind(sender).execute(&db.pool).await.unwrap();
    assert!(!still_unread(&db.pool, &pending).await.unwrap());
    sqlx::query("UPDATE users SET preferences='{}'::jsonb WHERE id=$1")
        .bind(user)
        .execute(&db.pool)
        .await
        .unwrap();
    sqlx::query("UPDATE conversation_notification_preferences SET muted=TRUE")
        .execute(&db.pool)
        .await
        .unwrap();
    db.incoming(user).await;
    assert!(
        still_unread(&db.pool, &pending).await.unwrap(),
        "an unmuted sender still alerts when another conversation is muted"
    );
    let unread: i64 = sqlx::query_scalar("SELECT count(*) FROM chat_messages")
        .fetch_one(&db.pool)
        .await
        .unwrap();
    let read: i64 = sqlx::query_scalar("SELECT count(*) FROM chat_read_cursors")
        .fetch_one(&db.pool)
        .await
        .unwrap();
    assert_eq!(
        (unread, read),
        (2, 0),
        "policy never changes messages or read cursors"
    );
    db.close().await;
}

#[tokio::test]
#[ignore = "requires a migrated disposable TEST_DATABASE_URL"]
async fn database_notifications_quiet_hours_follow_midnight_and_daylight_saving() {
    let db = IsolatedPushDatabase::new().await;
    let user = db.user().await;
    let principal = db.session(user).await;
    save_subscription(
        &db.pool,
        &principal,
        "https://web.push.apple.com/isolated-quiet",
    )
    .await
    .unwrap();
    db.incoming(user).await;
    enqueue(&db.pool, user).await;
    db.due().await;
    let pending = claim_pending(&db.pool, &crate::shutdown::DrainSignal::default())
        .await
        .unwrap()
        .pop()
        .unwrap();
    sqlx::query("INSERT INTO account_notification_preferences(user_id,quiet_start,quiet_end,quiet_timezone) VALUES($1,1320,420,'America/New_York')")
        .bind(user).execute(&db.pool).await.unwrap();
    for (instant, allowed) in [
        ("2026-07-01T01:59:59Z", true),
        ("2026-07-01T02:00:00Z", false),
        ("2026-07-01T04:00:00Z", false),
        ("2026-07-01T10:59:59Z", false),
        ("2026-07-01T11:00:00Z", true),
        ("2026-01-01T11:59:59Z", false),
        ("2026-01-01T12:00:00Z", true),
    ] {
        assert_eq!(
            still_unread_at(&db.pool, &pending, instant.parse().unwrap())
                .await
                .unwrap(),
            allowed,
            "{instant}"
        );
    }
    sqlx::query("UPDATE account_notification_preferences SET quiet_start=60,quiet_end=120")
        .execute(&db.pool)
        .await
        .unwrap();
    for (instant, allowed) in [
        ("2026-11-01T04:59:59Z", true),
        ("2026-11-01T05:00:00Z", false),
        ("2026-11-01T05:59:59Z", false),
        ("2026-11-01T06:00:00Z", false),
        ("2026-11-01T06:59:59Z", false),
        ("2026-11-01T07:00:00Z", true),
        ("2026-03-08T06:59:59Z", false),
        ("2026-03-08T07:00:00Z", true),
    ] {
        assert_eq!(
            still_unread_at(&db.pool, &pending, instant.parse().unwrap())
                .await
                .unwrap(),
            allowed,
            "{instant}"
        );
    }
    db.close().await;
}
