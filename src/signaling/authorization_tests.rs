//! Passive authorization contract tests. Requests use the real in-process Axum
//! router; the ignored cases require an explicitly disposable PostgreSQL cluster.

use super::*;
use crate::auth::{access_tokens, session};
use crate::ids::fixtures::rid;
use crate::ids::{MessageId, ParticipantId};
use crate::room::roles::{self, Role};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use tower::ServiceExt;
use uuid::Uuid;

#[path = "auth_secret_canary_tests.rs"]
mod secret_canary_tests;

#[path = "appearance_tests.rs"]
mod appearance_tests;

#[path = "auth_session_tests.rs"]
mod auth_session_tests;

#[path = "account_updates_tests.rs"]
mod account_updates_tests;

#[path = "public_seed_tests.rs"]
mod public_seed_tests;

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(super) struct Manifest {
    schema_version: u8,
    pub(super) http: Vec<HttpOperation>,
    pub(super) websocket: Vec<SocketOperation>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct HttpOperation {
    method: String,
    path: String,
    handler: String,
    policy: String,
    body: Option<Value>,
    unauthenticated_status: Option<u16>,
    checks: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct SocketOperation {
    pub(super) variant: String,
    pub(super) operation: String,
    pub(super) boundary: String,
    pub(super) lobby: String,
    pub(super) body: Value,
    checks: Vec<String>,
}

pub(super) fn manifest() -> Manifest {
    let value: Manifest = serde_json::from_str(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/security/authorization/operations.json"
    )))
    .unwrap();
    assert_eq!(value.schema_version, 1);
    value
}

#[test]
fn authorization_role_policy_matches_independent_expected_matrix() {
    use Role::*;
    let roles = [Guest, User, Member, Moderator, Admin, Owner];
    // Explicit product policy, indexed Guest through Owner. Avoid deriving the
    // oracle from Role ordering or repeating its comparison implementation.
    let permitted_targets: [&[Role]; 6] = [
        &[],
        &[],
        &[],
        &[Guest, User, Member],
        &[Guest, User, Member, Moderator],
        &[Guest, User, Member, Moderator, Admin],
    ];
    for (index, actor) in roles.into_iter().enumerate() {
        assert_eq!(
            actor.can_change_settings(),
            [false, false, false, false, true, true][index]
        );
        assert_eq!(
            actor.can_admit_lobby(),
            [false, false, false, true, true, true][index]
        );
        for moderated in [false, true] {
            let allowed = !moderated || [false, false, true, true, true, true][index];
            assert_eq!(actor.can_chat(moderated), allowed, "{actor:?} chat");
            assert_eq!(
                actor.can_broadcast(moderated),
                allowed,
                "{actor:?} broadcast"
            );
        }
        for target in roles {
            let allowed = permitted_targets[index].contains(&target);
            assert_eq!(
                actor.can_moderate(target),
                allowed,
                "{actor:?} -> {target:?}"
            );
            for grant in roles {
                assert_eq!(
                    actor.can_set_role(target, grant),
                    allowed && permitted_targets[index].contains(&grant),
                    "{actor:?} changes {target:?} to {grant:?}"
                );
            }
        }
    }
}

// This parser follows the real Router expression, including nested prefixes and
// chained method handlers. An unrecognised router construction fails instead of
// silently omitting a route from the policy inventory.
type Route = (String, String, String);
fn path(expression: &syn::Expr) -> String {
    let syn::Expr::Path(value) = expression else {
        panic!("expected handler path")
    };
    value
        .path
        .segments
        .iter()
        .map(|part| part.ident.to_string())
        .collect::<Vec<_>>()
        .join("::")
}
fn literal(expression: &syn::Expr) -> String {
    let syn::Expr::Lit(value) = expression else {
        panic!("expected literal route")
    };
    let syn::Lit::Str(value) = &value.lit else {
        panic!("expected string route")
    };
    value.value()
}
fn methods(expression: &syn::Expr) -> Vec<(String, String)> {
    match expression {
        syn::Expr::Call(call) => {
            let method = path(&call.func);
            assert!(
                ["get", "post", "put", "patch", "delete", "head", "options"]
                    .contains(&method.as_str())
            );
            assert_eq!(call.args.len(), 1);
            vec![(method.to_ascii_uppercase(), path(&call.args[0]))]
        }
        syn::Expr::MethodCall(call) => {
            let mut rows = methods(&call.receiver);
            let method = call.method.to_string();
            if method != "layer" {
                assert!(
                    ["get", "post", "put", "patch", "delete", "head", "options"]
                        .contains(&method.as_str())
                );
                assert_eq!(call.args.len(), 1);
                rows.push((method.to_ascii_uppercase(), path(&call.args[0])));
            }
            rows
        }
        _ => panic!("unsupported method router"),
    }
}
fn routes(expression: &syn::Expr, bindings: &BTreeMap<String, Vec<Route>>) -> Vec<Route> {
    match expression {
        syn::Expr::Call(call) => match path(&call.func).as_str() {
            "Router::new" => {
                assert!(call.args.is_empty());
                Vec::new()
            }
            // A group behind its own address budget: the routes are its first argument.
            "budgeted" => {
                assert_eq!(call.args.len(), 2);
                routes(&call.args[0], bindings)
            }
            other => panic!("unreviewed router constructor: {other}"),
        },
        syn::Expr::Path(_) => bindings
            .get(&path(expression))
            .expect("known router binding")
            .clone(),
        syn::Expr::MethodCall(call) => {
            let mut rows = routes(&call.receiver, bindings);
            match call.method.to_string().as_str() {
                "route" => {
                    assert_eq!(call.args.len(), 2);
                    let route = literal(&call.args[0]);
                    rows.extend(
                        methods(&call.args[1])
                            .into_iter()
                            .map(|(method, handler)| (method, route.clone(), handler)),
                    );
                }
                "merge" => rows.extend(routes(&call.args[0], bindings)),
                "nest" => {
                    let prefix = literal(&call.args[0]);
                    rows.extend(routes(&call.args[1], bindings).into_iter().map(
                        |(method, route, handler)| {
                            let route = if route == "/" {
                                prefix.clone()
                            } else {
                                format!("{prefix}{route}")
                            };
                            (method, route, handler)
                        },
                    ));
                }
                "layer" | "with_state" => {}
                other => panic!("unreviewed Router method: {other}"),
            }
            rows
        }
        _ => panic!("unsupported router expression"),
    }
}

#[derive(Default)]
struct TestInventory(BTreeSet<String>);
impl<'ast> syn::visit::Visit<'ast> for TestInventory {
    fn visit_item_fn(&mut self, item: &'ast syn::ItemFn) {
        if item.attrs.iter().any(|attribute| {
            attribute
                .path()
                .segments
                .last()
                .is_some_and(|segment| segment.ident == "test")
        }) {
            self.0.insert(item.sig.ident.to_string());
        }
        syn::visit::visit_item_fn(self, item);
    }
}
fn collect_tests(directory: &std::path::Path, inventory: &mut TestInventory) {
    use syn::visit::Visit;
    for entry in std::fs::read_dir(directory).unwrap() {
        let entry = entry.unwrap();
        let kind = entry.file_type().unwrap();
        assert!(!kind.is_symlink(), "test inventory never follows symlinks");
        if kind.is_dir() {
            collect_tests(&entry.path(), inventory);
        } else if entry
            .path()
            .extension()
            .is_some_and(|extension| extension == "rs")
        {
            let source = std::fs::read_to_string(entry.path()).unwrap();
            inventory.visit_file(&syn::parse_file(&source).unwrap());
        }
    }
}

#[test]
fn authorization_inventory_matches_actual_routes_handlers_and_message_variants() {
    let manifest = manifest();
    let mut tests = TestInventory::default();
    collect_tests(
        &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
        &mut tests,
    );
    for checks in manifest
        .http
        .iter()
        .map(|row| &row.checks)
        .chain(manifest.websocket.iter().map(|row| &row.checks))
    {
        assert!(
            !checks.is_empty(),
            "every operation needs executable coverage"
        );
        for check in checks {
            assert!(
                tests.0.contains(check),
                "coverage test disappeared: {check}"
            );
        }
    }
    let source = syn::parse_file(include_str!("routes.rs")).unwrap();
    let router = source
        .items
        .iter()
        .filter_map(|item| match item {
            syn::Item::Impl(item) => Some(item),
            _ => None,
        })
        .flat_map(|item| &item.items)
        .find_map(|item| match item {
            syn::ImplItem::Fn(item) if item.sig.ident == "router" => Some(item),
            _ => None,
        })
        .unwrap();
    let mut bindings = BTreeMap::new();
    for statement in &router.block.stmts {
        if let syn::Stmt::Local(local) = statement
            && let syn::Pat::Ident(binding) = &local.pat
            && (binding.ident.to_string().ends_with("routes"))
        {
            let value = routes(&local.init.as_ref().unwrap().expr, &bindings);
            assert!(bindings.insert(binding.ident.to_string(), value).is_none());
        }
    }
    let actual: BTreeSet<_> = bindings.remove("routes").unwrap().into_iter().collect();
    let expected: BTreeSet<_> = manifest
        .http
        .iter()
        .map(|row| (row.method.clone(), row.path.clone(), row.handler.clone()))
        .collect();
    assert_eq!(expected.len(), manifest.http.len(), "duplicate HTTP policy");
    assert_eq!(
        actual, expected,
        "every route/method must name its actual handler and policy"
    );
    for row in &manifest.http {
        assert_eq!(
            row.unauthenticated_status.is_some(),
            !matches!(
                row.policy.as_str(),
                "current-session" | "current-session-or-room-grant" | "guest-or-ticket"
            )
        );
        assert!(
            [
                "current-session",
                "current-session-or-room-grant",
                "registration",
                "credentials",
                "refresh-cookie",
                "bearer-or-refresh-cookie",
                "recovery-key",
                "registration-challenge",
                "public-challenge",
                "passkey-challenge",
                "public-profile",
                "public-directory",
                "anonymous-bounded",
                "guest-or-ticket",
                "public-health",
                "public-capabilities",
                "public-readiness",
                "metrics-bearer",
                "metrics-bearer-opt-in"
            ]
            .contains(&row.policy.as_str()),
            "unreviewed policy {}",
            row.policy
        );
    }
    let protocol = syn::parse_file(include_str!("protocol.rs")).unwrap();
    let variants: BTreeSet<_> = protocol
        .items
        .iter()
        .find_map(|item| match item {
            syn::Item::Enum(item) if item.ident == "ClientMessage" => Some(
                item.variants
                    .iter()
                    .map(|value| value.ident.to_string())
                    .collect(),
            ),
            _ => None,
        })
        .unwrap();
    let declared: BTreeSet<_> = manifest
        .websocket
        .iter()
        .map(|row| row.variant.clone())
        .collect();
    assert_eq!(declared.len(), manifest.websocket.len());
    assert_eq!(
        variants, declared,
        "new ClientMessage requires a reviewed boundary fixture"
    );
    for row in manifest.websocket {
        let decoded: protocol::ClientMessage = serde_json::from_value(row.body).unwrap();
        assert_eq!(socket_boundary(&decoded), row.boundary);
        assert_eq!(
            serde_json::to_value(decoded).unwrap()["type"],
            row.operation
        );
    }
}

struct Fixture {
    server: SignalingServer,
    pool: PgPool,
    users: Vec<Uuid>,
    sessions: Vec<Uuid>,
    tokens: Vec<String>,
}
impl Fixture {
    async fn new(count: usize) -> Self {
        Self::configured(count, &crate::config::Config::for_tests()).await
    }
    /// A server on the disposable database with this configuration.
    async fn configured(count: usize, config: &crate::config::Config) -> Self {
        assert_eq!(
            std::env::var("DISPOSABLE_TEST_DATABASE").as_deref(),
            Ok("1")
        );
        let options = std::env::var("TEST_DATABASE_URL")
            .expect("disposable database")
            .parse::<sqlx::postgres::PgConnectOptions>()
            .unwrap()
            .options([("statement_timeout", "5s"), ("lock_timeout", "5s")]);
        let pool = sqlx::postgres::PgPoolOptions::new()
            .max_connections(6)
            .acquire_timeout(Duration::from_secs(5))
            .connect_with(options)
            .await
            .unwrap();
        crate::db::MIGRATOR.run(&pool).await.unwrap();
        let metrics = ServerMetrics::new();
        let mut media = crate::media::config::MediaConfig::default();
        media.worker_config.num_workers = 1;
        media.webrtc_server_port_base = 0;
        let manager = Arc::new(
            RoomManager::new(
                crate::room::ManagerSettings::default(),
                media,
                metrics.clone(),
                Some(pool.clone()),
            )
            .await
            .unwrap(),
        );
        let mut server =
            SignalingServer::new(manager, metrics, Some(pool.clone()), config).unwrap();
        server.registration_enabled = false;
        server.metrics_token = Some("disposable-policy-metrics-secret-at-least-32-bytes".into());
        server.webauthn = Some(Arc::new(
            webauthn_rs::prelude::WebauthnBuilder::new(
                "localhost",
                &url::Url::parse("https://localhost").unwrap(),
            )
            .unwrap()
            .build()
            .unwrap(),
        ));
        server.challenge_store = Some(Arc::new(ChallengeStore::new()));
        let mut result = Self {
            server,
            pool,
            users: Vec::new(),
            sessions: Vec::new(),
            tokens: Vec::new(),
        };
        for _ in 0..count {
            let id = Uuid::new_v4();
            sqlx::query("INSERT INTO users(id,email,display_name) VALUES($1,$2,'Policy fixture')")
                .bind(id)
                .bind(format!("{id}@policy.invalid"))
                .execute(&result.pool)
                .await
                .unwrap();
            let sid = session::create_session(
                &result.pool,
                &id,
                &session::generate_refresh_token().unwrap(),
            )
            .await
            .unwrap();
            result.users.push(id);
            result.sessions.push(sid);
            let token = result.token(sid).await;
            result.tokens.push(token);
        }
        result
    }
    /// A fresh access token for session `sid`, issued through the session row.
    async fn token(&self, sid: Uuid) -> String {
        access_tokens::fixtures::issue(&self.pool, sid).await
    }
    async fn request(
        &self,
        operation: &HttpOperation,
        token: Option<&str>,
        sequence: u16,
    ) -> Response {
        let mut request = Request::builder().method(operation.method.as_str()).uri(
            operation
                .path
                .replace("{id}", "00000000-0000-4000-8000-000000000001")
                .replace("{peer}", "00000000-0000-4000-8000-000000000003")
                .replace("{messageId}", "00000000-0000-4000-8000-000000000004")
                .replace("{target}", "00000000-0000-4000-8000-000000000006")
                .replace("{participant}", "00000000-0000-4000-8000-000000000006")
                .replace("{ban}", "00000000-0000-4000-8000-000000000007")
                .replace("{report}", "00000000-0000-4000-8000-000000000008")
                .replace("{section}", "members")
                .replace("{invite_id}", "00000000-0000-4000-8000-000000000002"),
        );
        if let Some(token) = token {
            request = request.header(header::AUTHORIZATION, format!("Bearer {token}"));
        }
        let body = if let Some(body) = &operation.body {
            request = request.header(header::CONTENT_TYPE, "application/json");
            Body::from(body.to_string())
        } else {
            Body::empty()
        };
        let mut request = request.body(body).unwrap();
        // Each table row is an independent request case, not a rate-limit test.
        request
            .extensions_mut()
            .insert(ConnectInfo(SocketAddr::from((
                [192, 0, (sequence >> 8) as u8, sequence as u8],
                12345,
            ))));
        self.server.clone().router().oneshot(request).await.unwrap()
    }
    async fn finish(self) {
        self.server.begin_draining();
        sqlx::query("DELETE FROM invites WHERE created_by = ANY($1)")
            .bind(&self.users)
            .execute(&self.pool)
            .await
            .unwrap();
        sqlx::query("DELETE FROM rooms WHERE owner_id = ANY($1)")
            .bind(&self.users)
            .execute(&self.pool)
            .await
            .unwrap();
        sqlx::query("DELETE FROM users WHERE id = ANY($1)")
            .bind(&self.users)
            .execute(&self.pool)
            .await
            .unwrap();
        self.pool.close().await;
    }
}

#[tokio::test]
#[ignore = "requires DISPOSABLE_TEST_DATABASE=1 and TEST_DATABASE_URL"]
async fn authorization_database_every_authenticated_route_rejects_missing_or_noncurrent_sessions() {
    let fixture = Fixture::new(3).await;
    // A token is bound to its own session, so one naming another account's
    // session cannot be built: the cases are what an opaque token can be.
    let unknown = "A".repeat(43);
    let ended = session::create_session(
        &fixture.pool,
        &fixture.users[1],
        &session::generate_refresh_token().unwrap(),
    )
    .await
    .unwrap();
    let absent_session = fixture.token(ended).await;
    sqlx::query("DELETE FROM sessions WHERE id=$1")
        .bind(ended)
        .execute(&fixture.pool)
        .await
        .unwrap();
    let expired_token = fixture.token(fixture.sessions[1]).await;
    sqlx::query(
        "UPDATE session_access_tokens SET expires_at = clock_timestamp() - interval '1 second'
         WHERE token_hash=$1",
    )
    .bind(session::hash_token(&expired_token))
    .execute(&fixture.pool)
    .await
    .unwrap();
    // The session row survives the version change; the token's version does not match.
    let stale_version = fixture.tokens[2].clone();
    sqlx::query("UPDATE users SET auth_version = auth_version + 1 WHERE id=$1")
        .bind(fixture.users[2])
        .execute(&fixture.pool)
        .await
        .unwrap();
    sqlx::query(
        "UPDATE sessions SET expires_at = clock_timestamp() - interval '1 second' WHERE id=$1",
    )
    .bind(fixture.sessions[0])
    .execute(&fixture.pool)
    .await
    .unwrap();
    let mut sequence = 1;
    for row in manifest().http.iter().filter(|row| {
        matches!(
            row.policy.as_str(),
            "current-session" | "current-session-or-room-grant"
        )
    }) {
        for (label, token) in [
            ("missing", None),
            ("unknown token", Some(unknown.as_str())),
            ("absent session", Some(absent_session.as_str())),
            ("expired token", Some(expired_token.as_str())),
            ("stale version", Some(stale_version.as_str())),
            ("expired session", Some(fixture.tokens[0].as_str())),
        ] {
            let response = fixture.request(row, token, sequence).await;
            assert_eq!(
                response.status(),
                StatusCode::UNAUTHORIZED,
                "{} {}: {label}",
                row.method,
                row.path
            );
            sequence += 1;
        }
    }
    let unchanged: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM users WHERE id = ANY($1) AND display_name='Policy fixture' AND auth_version=CASE WHEN id=$2 THEN 1 ELSE 0 END AND password_hash IS NULL")
        .bind(&fixture.users).bind(fixture.users[2]).fetch_one(&fixture.pool).await.unwrap();
    assert_eq!(
        unchanged, 3,
        "denied account writes leave identity and credentials unchanged"
    );
    let created: i64 = sqlx::query_scalar("SELECT (SELECT COUNT(*) FROM rooms WHERE owner_id=ANY($1)) + (SELECT COUNT(*) FROM invites WHERE created_by=ANY($1))")
        .bind(&fixture.users).fetch_one(&fixture.pool).await.unwrap();
    assert_eq!(
        created, 0,
        "denied requests cannot create rooms or invitations"
    );
    fixture.finish().await;
}

fn operation(method: &str, path: String, body: Option<Value>) -> HttpOperation {
    HttpOperation {
        method: method.into(),
        path,
        body,
        handler: String::new(),
        policy: "current-session".into(),
        unauthenticated_status: None,
        checks: Vec::new(),
    }
}

#[tokio::test]
#[ignore = "requires DISPOSABLE_TEST_DATABASE=1 and TEST_DATABASE_URL"]
async fn authorization_database_inbox_offline_delivery_read_sync_and_consent() {
    async fn data(response: Response) -> Value {
        assert_eq!(response.status(), StatusCode::OK);
        serde_json::from_slice(
            &axum::body::to_bytes(response.into_body(), 256 * 1024)
                .await
                .unwrap(),
        )
        .unwrap()
    }
    let fixture = Fixture::new(3).await;
    let alice = fixture.users[0];
    let bob = fixture.users[1];
    let stranger = fixture.users[2];
    let initial = crate::signaling::protocol::ChatEntry {
        message_id: MessageId::random(),
        client_message_id: "initial-room-pm".into(),
        participant_id: ParticipantId::from(alice),
        participant_name: "Alice".into(),
        recipient_id: Some(ParticipantId::from(bob)),
        recipient_name: Some("Bob".into()),
        content: "First conversation together in a room".into(),
        attachments: Vec::new(),
        sent_at: chrono::Utc::now() - chrono::Duration::seconds(1),
        removed_at: None,
        revision: 0,
        edited_at: None,
        chat_style: Default::default(),
        reply_to: None,
        account_conversation: None,
        reactions: vec![],
    };
    crate::room::history::persist_message(
        &fixture.pool,
        None,
        Uuid::new_v4(),
        true,
        90,
        &initial,
        &[],
    )
    .await
    .unwrap();
    // Nobody joins a runtime room: the recipient is offline throughout this test.
    let payload =
        json!({"clientMessageId":"offline-reply","content":"A message while you are away"});
    let send = operation(
        "POST",
        format!("/api/auth/inbox/{bob}/messages"),
        Some(payload.clone()),
    );
    let saved = data(fixture.request(&send, Some(&fixture.tokens[0]), 1).await).await;
    let retry = data(fixture.request(&send, Some(&fixture.tokens[0]), 2).await).await;
    assert_eq!(
        saved["messageId"], retry["messageId"],
        "HTTP retry is idempotent"
    );
    let react = operation(
        "PUT",
        format!(
            "/api/auth/inbox/{alice}/messages/{}/reactions",
            saved["messageId"].as_str().unwrap()
        ),
        Some(json!({"emoji":"👍","present":true})),
    );
    for sequence in [101, 102] {
        let receipt = data(
            fixture
                .request(&react, Some(&fixture.tokens[1]), sequence)
                .await,
        )
        .await;
        assert_eq!(receipt["messageId"], saved["messageId"]);
        assert_eq!(receipt["reactions"][0]["participantIds"], json!([bob]));
    }
    assert_eq!(
        fixture
            .request(&react, Some(&fixture.tokens[2]), 103)
            .await
            .status(),
        StatusCode::BAD_REQUEST,
        "a retained message id cannot authorize another account conversation"
    );
    // Bob editing Alice's message and Alice editing one that is not there get
    // the same answer; an edit addressed to her own account gets the accounts'.
    let alices_message = saved["messageId"].as_str().unwrap().to_owned();
    for (token, peer, message, sequence, answer) in [
        (1, alice, alices_message.clone(), 104, "Message unavailable"),
        (
            0,
            bob,
            Uuid::new_v4().to_string(),
            105,
            "Message unavailable",
        ),
        (
            0,
            alice,
            alices_message,
            106,
            "Message unavailable or changed; refresh before editing",
        ),
    ] {
        let edit = operation(
            "PUT",
            format!("/api/auth/inbox/{peer}/messages/{message}"),
            Some(json!({"content":"Not this account's to change","expectedRevision":0})),
        );
        let response = fixture
            .request(&edit, Some(&fixture.tokens[token]), sequence)
            .await;
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        let body: Value = serde_json::from_slice(
            &axum::body::to_bytes(response.into_body(), 16 * 1024)
                .await
                .unwrap(),
        )
        .unwrap();
        assert_eq!(body["error"], answer, "edit of {message} with {peer}");
    }
    let conflict = operation(
        "POST",
        format!("/api/auth/inbox/{bob}/messages"),
        Some(json!({"clientMessageId":"offline-reply","content":"different"})),
    );
    assert_eq!(
        fixture
            .request(&conflict, Some(&fixture.tokens[0]), 3)
            .await
            .status(),
        StatusCode::BAD_REQUEST
    );
    let messages = operation("GET", format!("/api/auth/inbox/{alice}/messages"), None);
    let history = data(
        fixture
            .request(&messages, Some(&fixture.tokens[1]), 4)
            .await,
    )
    .await;
    assert_eq!(history["messages"].as_array().unwrap().len(), 2);
    assert_eq!(history["messages"][1]["content"], payload["content"]);
    assert_eq!(history["retentionDays"], 90);
    let inbox = operation("GET", "/api/auth/inbox".into(), None);
    let unread = data(fixture.request(&inbox, Some(&fixture.tokens[1]), 5).await).await;
    assert_eq!(unread["conversations"][0]["unreadCount"], 2);
    let read = operation(
        "PUT",
        format!("/api/auth/inbox/{alice}/read"),
        Some(json!({"messageId":saved["messageId"]})),
    );
    let marker = data(fixture.request(&read, Some(&fixture.tokens[1]), 6).await).await;
    assert_eq!(marker["readMessageId"], saved["messageId"]);
    let read_back = data(
        fixture
            .request(&messages, Some(&fixture.tokens[1]), 7)
            .await,
    )
    .await;
    assert_eq!(read_back["readMessageId"], saved["messageId"]);
    let unread = data(fixture.request(&inbox, Some(&fixture.tokens[1]), 8).await).await;
    assert_eq!(unread["conversations"][0]["unreadCount"], 0);
    let foreign = data(
        fixture
            .request(&messages, Some(&fixture.tokens[2]), 9)
            .await,
    )
    .await;
    assert!(
        foreign["messages"].as_array().unwrap().is_empty(),
        "a guessed peer never reveals somebody else's conversation"
    );
    assert_eq!(
        fixture
            .request(&read, Some(&fixture.tokens[2]), 10)
            .await
            .status(),
        StatusCode::BAD_REQUEST
    );
    let unsolicited = operation(
        "POST",
        format!("/api/auth/inbox/{stranger}/messages"),
        Some(payload),
    );
    assert_eq!(
        fixture
            .request(&unsolicited, Some(&fixture.tokens[0]), 11)
            .await
            .status(),
        StatusCode::BAD_REQUEST,
        "only existing contacts can be messaged outside a room"
    );
    for (index, user, preferences) in [
        (12, bob, json!({"allowPrivateMessages":false})),
        (
            13,
            bob,
            json!({"ignored":[{"id":alice.to_string(),"name":"Alice"}]}),
        ),
        (
            14,
            alice,
            json!({"ignored":[{"id":bob.to_string(),"name":"Bob"}]}),
        ),
    ] {
        sqlx::query("UPDATE users SET preferences='{}'::jsonb WHERE id=ANY($1)")
            .bind(vec![alice, bob])
            .execute(&fixture.pool)
            .await
            .unwrap();
        sqlx::query("UPDATE users SET preferences=$2 WHERE id=$1")
            .bind(user)
            .bind(preferences)
            .execute(&fixture.pool)
            .await
            .unwrap();
        let confirmed = data(
            fixture
                .request(&send, Some(&fixture.tokens[0]), index + 20)
                .await,
        )
        .await;
        assert_eq!(
            confirmed["messageId"], saved["messageId"],
            "a known-success retry returns its receipt after consent changes, without redelivery"
        );
        let denied = operation(
            "POST",
            format!("/api/auth/inbox/{bob}/messages"),
            Some(
                json!({"clientMessageId":format!("denied-{index}"),"content":"must not be delivered"}),
            ),
        );
        assert_eq!(
            fixture
                .request(&denied, Some(&fixture.tokens[0]), index)
                .await
                .status(),
            StatusCode::BAD_REQUEST,
            "account consent and either side's ignore list are enforced"
        );
        assert_eq!(
            fixture
                .request(&react, Some(&fixture.tokens[1]), index + 40)
                .await
                .status(),
            StatusCode::BAD_REQUEST,
            "private reaction writes also require current mutual account consent"
        );
    }
    let count: i64 =
        sqlx::query_scalar("SELECT count(*) FROM chat_messages WHERE sender_account=$1")
            .bind(alice)
            .fetch_one(&fixture.pool)
            .await
            .unwrap();
    assert_eq!(
        count, 2,
        "idempotent retries and denied sends never create extra messages"
    );
    fixture.finish().await;
}

#[tokio::test]
#[ignore = "requires DISPOSABLE_TEST_DATABASE=1 and TEST_DATABASE_URL"]
async fn authorization_database_room_roles_and_owner_mutations_do_not_cross_rooms_or_accounts() {
    let mut fixture = Fixture::new(5).await;
    // Make the credential budget deterministic and exhaust it through the real
    // ticket route. Room administration must still use its own HTTP admission.
    fixture.server.principal_auth_limiter = PrincipalRateLimiter::new(1);
    let room = rid(&format!("policy-{}", Uuid::new_v4()));
    let other_room = rid(&format!("policy-{}", Uuid::new_v4()));
    for (id, owner) in [(&room, fixture.users[4]), (&other_room, fixture.users[0])] {
        sqlx::query("INSERT INTO rooms(id,owner_id,display_name) VALUES($1,$2,'Policy room')")
            .bind(id)
            .bind(owner)
            .execute(&fixture.pool)
            .await
            .unwrap();
    }
    for (index, role) in [(1, Role::Member), (2, Role::Moderator), (3, Role::Admin)] {
        roles::set_role(
            &fixture.pool,
            &room,
            &fixture.users[index],
            role,
            &fixture.users[4],
        )
        .await
        .unwrap();
    }
    let mut sequence = 1;
    let ticket = operation("POST", "/api/auth/ws-ticket".into(), Some(json!({})));
    for token in &fixture.tokens {
        for status in [StatusCode::OK, StatusCode::TOO_MANY_REQUESTS] {
            assert_eq!(
                fixture
                    .request(&ticket, Some(token), sequence)
                    .await
                    .status(),
                status,
                "the account credential budget is exhausted through HTTP"
            );
            sequence += 1;
        }
    }
    let expected = [
        Role::User,
        Role::Member,
        Role::Moderator,
        Role::Admin,
        Role::Owner,
    ];
    for (index, role) in expected.into_iter().enumerate() {
        assert_eq!(
            roles::resolve_role(
                &fixture.pool,
                &room,
                Some(&fixture.users[index]),
                &fixture.users[4],
                true
            )
            .await
            .unwrap(),
            role
        );
        // Even an administrator in this room is only an ordinary user in the
        // other room; owner identity is taken from that room's actual row.
        let elsewhere = if index == 0 { Role::Owner } else { Role::User };
        assert_eq!(
            roles::resolve_role(
                &fixture.pool,
                &other_room,
                Some(&fixture.users[index]),
                &fixture.users[0],
                true
            )
            .await
            .unwrap(),
            elsewhere
        );
        // Saved-room administration uses the same account role without joining
        // a socket, and never treats authority in one room as authority elsewhere.
        for (suffix, allowed) in [
            ("", [false, false, true, true, true]),
            ("/members", [false, false, true, true, true]),
            ("/lobby", [false, false, true, true, true]),
            ("/reports", [false, false, true, true, true]),
            ("/history", [false, false, true, true, true]),
            ("/bans", [false, false, false, true, true]),
        ] {
            let read = operation(
                "GET",
                format!("/api/rooms/{room}/administration{suffix}"),
                None,
            );
            let response = fixture
                .request(&read, Some(&fixture.tokens[index]), sequence)
                .await;
            sequence += 1;
            assert_eq!(
                response.status(),
                if allowed[index] {
                    StatusCode::OK
                } else {
                    StatusCode::FORBIDDEN
                },
                "administration {suffix} as {role:?}"
            );
            assert!(
                response.headers()[header::CACHE_CONTROL]
                    .to_str()
                    .unwrap()
                    .split(',')
                    .any(|directive| directive.trim() == "no-store"),
                "administration responses cannot be stored by a browser or shared cache"
            );
        }
        let elsewhere_read = operation(
            "GET",
            format!("/api/rooms/{other_room}/administration"),
            None,
        );
        assert_eq!(
            fixture
                .request(&elsewhere_read, Some(&fixture.tokens[index]), sequence)
                .await
                .status(),
            if index == 0 {
                StatusCode::OK
            } else {
                StatusCode::FORBIDDEN
            },
            "cross-room administration as {role:?}"
        );
        sequence += 1;
        let patch = operation(
            "PATCH",
            format!("/api/rooms/{room}/administration/settings"),
            Some(json!({"allowChat":false})),
        );
        assert_eq!(
            fixture
                .request(&patch, Some(&fixture.tokens[index]), sequence)
                .await
                .status(),
            if index >= 3 {
                StatusCode::OK
            } else {
                StatusCode::FORBIDDEN
            },
            "administration settings as {role:?}"
        );
        sequence += 1;
        let chat: bool = sqlx::query_scalar("SELECT allow_chat FROM rooms WHERE id=$1")
            .bind(&room)
            .fetch_one(&fixture.pool)
            .await
            .unwrap();
        assert_eq!(chat, index < 3, "denied settings leave saved policy intact");
        let own_role = operation(
            "PUT",
            format!(
                "/api/rooms/{room}/administration/members/{}",
                fixture.users[index]
            ),
            Some(json!({"role":"member"})),
        );
        assert_eq!(
            fixture
                .request(&own_role, Some(&fixture.tokens[index]), sequence)
                .await
                .status(),
            StatusCode::FORBIDDEN,
            "an account cannot alter its own authority as {role:?}"
        );
        sequence += 1;
        let list = operation("GET", format!("/api/rooms/{room}/invites"), None);
        let response = fixture
            .request(&list, Some(&fixture.tokens[index]), sequence)
            .await;
        sequence += 1;
        assert_eq!(
            response.status(),
            [
                StatusCode::FORBIDDEN,
                StatusCode::FORBIDDEN,
                StatusCode::FORBIDDEN,
                StatusCode::OK,
                StatusCode::OK
            ][index],
            "list {role:?}"
        );
        for (grant, allowed) in [
            ("member", [false, false, false, true, true]),
            ("moderator", [false, false, false, true, true]),
            ("admin", [false, false, false, false, true]),
        ] {
            let create = operation("POST", list.path.clone(), Some(json!({"role":grant})));
            let response = fixture
                .request(&create, Some(&fixture.tokens[index]), sequence)
                .await;
            sequence += 1;
            let status = response.status();
            assert_eq!(
                status,
                if allowed[index] {
                    StatusCode::OK
                } else {
                    StatusCode::FORBIDDEN
                },
                "{role:?} invite role {grant}"
            );
            if status == StatusCode::OK {
                let data: Value = serde_json::from_slice(
                    &axum::body::to_bytes(response.into_body(), 16 * 1024)
                        .await
                        .unwrap(),
                )
                .unwrap();
                let revoke = operation(
                    "DELETE",
                    format!("{}/{}", list.path, data["id"].as_str().unwrap()),
                    None,
                );
                assert_eq!(
                    fixture
                        .request(&revoke, Some(&fixture.tokens[index]), sequence)
                        .await
                        .status(),
                    StatusCode::NO_CONTENT
                );
                sequence += 1;
            }
            assert!(
                crate::room::invites::list_room_invites(&fixture.pool, &room)
                    .await
                    .unwrap()
                    .is_empty(),
                "denied create cannot leave an invitation; allowed create was revoked"
            );
        }
        let identity = operation(
            "PATCH",
            format!("/api/rooms/{room}/identity"),
            Some(
                json!({"display_name":"Owner-selected label", "description":"", "image_url":null, "topic":null,
                    "name_style":{"color":"teal","style":"text"}, "topic_style":{"color":"violet","style":"bubble"}}),
            ),
        );
        let response = fixture
            .request(&identity, Some(&fixture.tokens[index]), sequence)
            .await;
        sequence += 1;
        assert_eq!(
            response.status(),
            if index == 4 {
                StatusCode::OK
            } else {
                StatusCode::NOT_FOUND
            },
            "identity {role:?}"
        );
        let saved: String = sqlx::query_scalar("SELECT display_name FROM rooms WHERE id=$1")
            .bind(&room)
            .fetch_one(&fixture.pool)
            .await
            .unwrap();
        assert_eq!(
            saved,
            if index == 4 {
                "Owner-selected label"
            } else {
                "Policy room"
            }
        );
    }
    let foreign_ban = Uuid::new_v4();
    let foreign_report = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO room_states(id,room_id,user_id,state,applied_by) VALUES($1,$2,$3,'banned',$3)",
    )
    .bind(foreign_ban)
    .bind(&other_room)
    .bind(fixture.users[0])
    .execute(&fixture.pool)
    .await
    .unwrap();
    sqlx::query("INSERT INTO room_reports(id,room_id,reporter_id,reporter_name,target_participant_id,target_name,reason) VALUES($1,$2,$3,'Reporter',$3,'Target','policy fixture')")
        .bind(foreign_report).bind(&other_room).bind(fixture.users[0].to_string())
        .execute(&fixture.pool).await.unwrap();
    for denied in [
        operation(
            "PUT",
            format!(
                "/api/rooms/{room}/administration/members/{}",
                fixture.users[0]
            ),
            Some(json!({"role":"member"})),
        ),
        operation(
            "DELETE",
            format!("/api/rooms/{room}/administration/bans/{foreign_ban}"),
            None,
        ),
        operation(
            "PUT",
            format!("/api/rooms/{room}/administration/reports/{foreign_report}"),
            Some(json!({"status":"dismissed"})),
        ),
    ] {
        assert_eq!(
            fixture
                .request(&denied, Some(&fixture.tokens[4]), sequence)
                .await
                .status(),
            StatusCode::NOT_FOUND,
            "another room's record cannot be changed through an owned room"
        );
        sequence += 1;
    }
    let unchanged: bool = sqlx::query_scalar("SELECT EXISTS(SELECT FROM room_states WHERE id=$1 AND room_id=$3) AND EXISTS(SELECT FROM room_reports WHERE id=$2 AND room_id=$3 AND status='open')")
        .bind(foreign_ban).bind(foreign_report).bind(&other_room)
        .fetch_one(&fixture.pool).await.unwrap();
    assert!(unchanged, "foreign bans and reports remain untouched");
    let healthy = operation("GET", format!("/api/rooms/{room}/administration"), None);
    assert_eq!(
        fixture
            .request(&healthy, Some(&fixture.tokens[4]), sequence)
            .await
            .status(),
        StatusCode::OK,
        "known absent records do not quarantine a healthy saved room"
    );
    sequence += 1;
    assert_eq!(
        fixture.server.room_manager().room_count().await,
        0,
        "HTTP administration never creates participant or media membership"
    );
    // A real invitation ID from a different tenant does not authorize deletion,
    // even when the caller owns the URL's room and can manage its invitations.
    let invite = crate::room::invites::create_room_invite(
        &fixture.pool,
        &other_room,
        Role::Member,
        1,
        1,
        fixture.users[0],
    )
    .await
    .unwrap()
    .unwrap();
    let revoke = operation(
        "DELETE",
        format!("/api/rooms/{room}/invites/{}", invite.details.id),
        None,
    );
    assert_eq!(
        fixture
            .request(&revoke, Some(&fixture.tokens[4]), sequence)
            .await
            .status(),
        StatusCode::NOT_FOUND
    );
    sequence += 1;
    assert_eq!(
        crate::room::invites::list_room_invites(&fixture.pool, &other_room)
            .await
            .unwrap()
            .len(),
        1
    );
    let create = operation("POST", "/api/auth/invites".into(), None);
    let response = fixture
        .request(&create, Some(&fixture.tokens[0]), sequence)
        .await;
    sequence += 1;
    assert_eq!(response.status(), StatusCode::OK);
    let data: Value = serde_json::from_slice(
        &axum::body::to_bytes(response.into_body(), 16 * 1024)
            .await
            .unwrap(),
    )
    .unwrap();
    let revoke = operation(
        "DELETE",
        format!("/api/auth/invites/{}", data["id"].as_str().unwrap()),
        None,
    );
    assert_eq!(
        fixture
            .request(&revoke, Some(&fixture.tokens[4]), sequence)
            .await
            .status(),
        StatusCode::NOT_FOUND
    );
    sequence += 1;
    assert_eq!(
        fixture
            .request(&revoke, Some(&fixture.tokens[0]), sequence)
            .await
            .status(),
        StatusCode::NO_CONTENT
    );
    // The successful own-session profile read proves the fixture does not deny
    // every credential; the handler returns the authenticated account, not a
    // client-supplied user identifier.
    let profile = operation("GET", "/api/auth/profile".into(), None);
    let response = fixture
        .request(&profile, Some(&fixture.tokens[3]), sequence + 1)
        .await;
    assert_eq!(response.status(), StatusCode::OK);
    let data: Value = serde_json::from_slice(
        &axum::body::to_bytes(response.into_body(), 16 * 1024)
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(data["id"], fixture.users[3].to_string());
    sequence += 2;
    assert_eq!(
        fixture
            .request(&ticket, Some(&fixture.tokens[4]), sequence)
            .await
            .status(),
        StatusCode::TOO_MANY_REQUESTS,
        "successful room reads and writes do not reset the credential budget"
    );
    sequence += 1;
    sqlx::query("UPDATE sessions SET expires_at=clock_timestamp()-interval '1 second' WHERE id=$1")
        .bind(fixture.sessions[4])
        .execute(&fixture.pool)
        .await
        .unwrap();
    for denied in [
        operation("GET", format!("/api/rooms/{room}/administration"), None),
        operation(
            "GET",
            format!("/api/rooms/{room}/administration/members"),
            None,
        ),
        operation(
            "PATCH",
            format!("/api/rooms/{room}/administration/settings"),
            Some(json!({"allowChat":true})),
        ),
        ticket,
    ] {
        assert_eq!(
            fixture
                .request(&denied, Some(&fixture.tokens[4]), sequence)
                .await
                .status(),
            StatusCode::UNAUTHORIZED,
            "an expired owner session remains unauthorized: {} {}",
            denied.method,
            denied.path
        );
        sequence += 1;
    }
    let chat: bool = sqlx::query_scalar("SELECT allow_chat FROM rooms WHERE id=$1")
        .bind(&room)
        .fetch_one(&fixture.pool)
        .await
        .unwrap();
    assert!(!chat, "expired administration cannot change saved policy");
    fixture.finish().await;
}

#[tokio::test]
#[ignore = "requires DISPOSABLE_TEST_DATABASE=1 and TEST_DATABASE_URL"]
async fn authorization_database_public_and_credential_routes_keep_their_declared_boundary() {
    let fixture = Fixture::new(1).await;
    for (index, row) in manifest().http.iter().enumerate() {
        if let Some(expected) = row.unauthenticated_status {
            let response = fixture
                .request(row, None, u16::try_from(index + 1).unwrap())
                .await;
            assert_eq!(
                response.status().as_u16(),
                expected,
                "{} {} ({})",
                row.method,
                row.path,
                row.policy
            );
            if row.policy == "public-challenge" {
                let data: Value = serde_json::from_slice(
                    &axum::body::to_bytes(response.into_body(), 32 * 1024)
                        .await
                        .unwrap(),
                )
                .unwrap();
                assert!(data["ceremony_id"].is_string());
                assert!(
                    data["publicKey"]["allowCredentials"]
                        .as_array()
                        .is_none_or(Vec::is_empty),
                    "anonymous discovery cannot disclose account credential IDs"
                );
            }
        }
    }
    let profile = operation(
        "GET",
        format!("/api/auth/profiles/{}", fixture.users[0]),
        None,
    );
    let response = fixture.request(&profile, None, 100).await;
    assert_eq!(response.status(), StatusCode::OK);
    let data: Value = serde_json::from_slice(
        &axum::body::to_bytes(response.into_body(), 16 * 1024)
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(data["id"], fixture.users[0].to_string());
    for field in [
        "email",
        "password_hash",
        "recovery_key_hash",
        "auth_version",
    ] {
        assert!(data.get(field).is_none(), "public profile exposed {field}");
    }
    fixture.finish().await;
}

fn socket_boundary(message: &protocol::ClientMessage) -> &'static str {
    use protocol::ClientMessage::*;
    match message {
        RenewAuthentication { .. } => "current-session-renewal",
        JoinRoom { .. } => "room-admission",
        LeaveRoom => "own-membership",
        GetRouterRtpCapabilities => "room-membership",
        GetAttachmentAccess { .. } => "authenticated-visible-room-attachment",
        CreateSendTransport => "room-membership",
        CreateRecvTransport => "room-membership",
        ReplaceRecvTransport { .. } => "room-membership",
        ConnectTransport { .. } => "room-membership",
        Produce { .. } => "room-membership",
        Consume { .. } => "room-membership",
        ResumeConsumer { .. } => "room-membership",
        PauseConsumer { .. } => "room-membership",
        CloseConsumer { .. } => "room-membership",
        CloseProducer { .. } => "room-membership",
        PauseProducer { .. } => "room-membership",
        ResumeProducer { .. } => "room-membership",
        Reconnect { .. } => "reconnect-binding",
        RestartIce { .. } => "room-membership",
        SetConsumerPreferredLayers { .. } => "room-membership",
        ChatMessage { .. } => "room-membership",
        PrivateMessage { .. } => "room-membership",
        RetryChatMessage(..) => "room-membership",
        SetChatPreferences { .. } => "room-membership",
        SetChatStyle { .. } => "room-membership",
        ReactToMessage { .. } => "room-membership",
        RemoveChatMessage { .. }
        | EditChatMessage { .. }
        | GetPinnedMessages { .. }
        | SetPinnedMessage { .. } => "room-membership",
        ChangeNickname { .. } => "room-membership",
        GetRoomSnapshot { .. } => "room-membership",
        GetChatHistory { .. } => "room-membership",
        MarkChatRead { .. } => "room-membership",
        SetRoomHistory { .. } => "room-membership",
        ListRoomBans { .. } => "room-membership",
        RemoveRoomBan { .. } => "room-membership",
        ListRoomMembers { .. } => "room-membership",
        SetMemberRole { .. } => "room-membership",
        ReportParticipant { .. } => "room-membership",
        ListRoomReports { .. } => "room-membership",
        ResolveRoomReport { .. } => "room-membership",
        ListModerationEvents { .. } => "room-membership",
        Typing { .. } => "room-membership",
        CloseCam { .. } => "room-membership",
        CamBan { .. } => "room-membership",
        CamUnban { .. } => "room-membership",
        TextMute { .. } => "room-membership",
        TextUnmute { .. } => "room-membership",
        Kick { .. } => "room-membership",
        Ban { .. } => "room-membership",
        Unban { .. } => "room-membership",
        SetRole { .. } => "room-membership",
        RequestVoice { .. } => "room-membership",
        UpdateRoomSettings { .. } => "room-membership",
        SetTopic { .. } => "room-membership",
        AdmitFromLobby { .. } => "room-membership",
        DenyFromLobby { .. } => "room-membership",
    }
}
