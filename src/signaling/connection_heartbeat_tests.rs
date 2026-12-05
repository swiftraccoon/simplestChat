//! Real loopback WebSockets exercise the production connection handler with a
//! short private timing policy; no browser or public service is used. The one
//! ignored authentication fixture requires the existing disposable test database.

use super::authentication::{RenewalOutcome, renew_authentication};
use super::*;
use crate::ids::ParticipantId;
use crate::ids::fixtures::rid;
use axum::{Router, extract::ws::WebSocketUpgrade, routing::get};
use tokio::sync::{Semaphore, broadcast};
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, tungstenite::Message as PeerMessage};

const TEST_IDLE: Duration = Duration::from_millis(500);
type Peer = WebSocketStream<MaybeTlsStream<tokio::net::TcpStream>>;

pub(super) async fn disposable_account_pool() -> sqlx::PgPool {
    use sqlx::postgres::{PgConnectOptions, PgPoolOptions};
    use std::str::FromStr;
    assert_eq!(
        std::env::var("DISPOSABLE_TEST_DATABASE").as_deref(),
        Ok("1")
    );
    let options = PgConnectOptions::from_str(
        &std::env::var("TEST_DATABASE_URL").expect("migrated disposable TEST_DATABASE_URL"),
    )
    .unwrap();
    assert!(matches!(options.get_host(), "127.0.0.1" | "::1"));
    assert!(options.get_socket().is_none());
    assert!(
        options
            .get_database()
            .is_some_and(|name| name.ends_with("_test"))
    );
    PgPoolOptions::new()
        .max_connections(4)
        .acquire_timeout(Duration::from_secs(3))
        .connect_with(options.options([
            ("statement_timeout", "8s"),
            ("lock_timeout", "6s"),
            ("idle_in_transaction_session_timeout", "15s"),
        ]))
        .await
        .unwrap()
}

enum MembershipEvent {
    Registered(tokio::sync::oneshot::Sender<()>),
    WaitingReceiver(tokio::sync::oneshot::Sender<()>),
    Stats(mpsc::Sender<crate::media::types::ReceiveBandwidthEstimate>),
}

tokio::task_local! {
    static MEMBERSHIP_EVENTS: Option<mpsc::UnboundedSender<MembershipEvent>>;
}

pub(super) async fn after_lobby_registration() {
    pause_at(MembershipEvent::Registered).await;
}

pub(super) async fn waiting_receiver_gate() {
    pause_at(MembershipEvent::WaitingReceiver).await;
}

async fn pause_at(event: fn(tokio::sync::oneshot::Sender<()>) -> MembershipEvent) {
    let (resume, wait) = tokio::sync::oneshot::channel();
    let observed = MEMBERSHIP_EVENTS
        .try_with(|events| {
            events
                .as_ref()
                .is_some_and(|events| events.send(event(resume)).is_ok())
        })
        .unwrap_or(false);
    if observed {
        wait.await.unwrap();
    }
}

pub(super) fn stats_started(sender: &mpsc::Sender<crate::media::types::ReceiveBandwidthEstimate>) {
    let _ = MEMBERSHIP_EVENTS.try_with(|events| {
        if let Some(events) = events {
            let _ = events.send(MembershipEvent::Stats(sender.clone()));
        }
    });
}

pub(super) struct Fixture {
    peer: Peer,
    pub(super) manager: Arc<RoomManager>,
    metrics: ServerMetrics,
    grace: GracePeriodMap,
    completed: mpsc::Receiver<()>,
    did_complete: bool,
    server: OwnedTask,
    _revocations: broadcast::Sender<(UserId, i64)>,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        self.manager.drain_signal().begin_draining();
        self.grace.close();
    }
}

impl Fixture {
    pub(super) async fn new() -> Self {
        Self::with_principal(None).await
    }

    async fn with_principal(principal: Option<Principal>) -> Self {
        Self::with_authentication(principal, None, None).await
    }

    async fn with_authentication(
        principal: Option<Principal>,
        pool: Option<sqlx::PgPool>,
        renewal_authenticator: Option<RenewalAuthenticator>,
    ) -> Self {
        Self::with_membership_events(principal, pool, renewal_authenticator, None).await
    }

    async fn with_membership_events(
        principal: Option<Principal>,
        pool: Option<sqlx::PgPool>,
        renewal_authenticator: Option<RenewalAuthenticator>,
        events: Option<mpsc::UnboundedSender<MembershipEvent>>,
    ) -> Self {
        let metrics = ServerMetrics::new();
        let manager = Arc::new(
            RoomManager::new_for_connection_tests_with_pool(metrics.clone(), pool.clone()).await,
        );
        let grace = GracePeriodMap::new();
        let (completed_tx, completed) = mpsc::channel(1);
        let (revocations, _) = broadcast::channel(4);
        let permits = Arc::new(Semaphore::new(1));
        let router = Router::new().route(
            "/ws",
            get({
                let manager = manager.clone();
                let metrics = metrics.clone();
                let grace = grace.clone();
                let revocations = revocations.clone();
                move |upgrade: WebSocketUpgrade| {
                    let events = events.clone();
                    let principal = principal.clone();
                    let pool = pool.clone();
                    let renewal_authenticator = renewal_authenticator.clone();
                    let manager = manager.clone();
                    let metrics = metrics.clone();
                    let grace = grace.clone();
                    let completed_tx = completed_tx.clone();
                    let revocations = revocations.subscribe();
                    let permits = permits.clone();
                    async move {
                        upgrade.on_upgrade(move |socket| async move {
                            MEMBERSHIP_EVENTS
                                .scope(
                                    events,
                                    handle_connection_with_timing(
                                        socket,
                                        manager,
                                        None,
                                        grace,
                                        metrics,
                                        permits.acquire_owned().await.unwrap(),
                                        principal,
                                        None,
                                        pool,
                                        crate::attachments::GrantKey::generate().unwrap(),
                                        revocations,
                                        renewal_authenticator,
                                        ConnectionTiming {
                                            idle_timeout: TEST_IDLE,
                                            heartbeat_interval: Duration::from_millis(75),
                                            membership_timeout: Duration::from_millis(25),
                                        },
                                    ),
                                )
                                .await;
                            let _ = completed_tx.send(()).await;
                        })
                    }
                }
            }),
        );
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
            .await
            .unwrap();
        let address = listener.local_addr().unwrap();
        let server = OwnedTask(tokio::spawn(async move {
            axum::serve(listener, router).await.unwrap();
        }));
        let (peer, _) = tokio_tungstenite::connect_async(format!("ws://{address}/ws"))
            .await
            .unwrap();
        Self {
            peer,
            manager,
            metrics,
            grace,
            completed,
            did_complete: false,
            server,
            _revocations: revocations,
        }
    }

    pub(super) async fn join(&mut self) -> anyhow::Result<serde_json::Value> {
        self.send(serde_json::json!({
            "type": "joinRoom", "roomId": "heartbeat-test", "participantName": "Quiet"
        }))
        .await?;
        tokio::time::timeout(Duration::from_secs(3), async {
            while let Some(message) = self.peer.next().await {
                if let PeerMessage::Text(text) = message? {
                    let value: serde_json::Value = serde_json::from_str(&text)?;
                    if value["type"] == "roomJoined" || value["type"] == "lobbyWaiting" {
                        return Ok(value);
                    }
                    anyhow::ensure!(value["type"] != "error", "join rejected: {value}");
                }
            }
            anyhow::bail!("connection closed before join")
        })
        .await?
    }

    pub(super) async fn request(
        &mut self,
        message: serde_json::Value,
        response_type: &str,
    ) -> anyhow::Result<serde_json::Value> {
        self.send(message).await?;
        tokio::time::timeout(Duration::from_secs(3), async {
            while let Some(message) = self.peer.next().await {
                if let PeerMessage::Text(text) = message? {
                    let value: serde_json::Value = serde_json::from_str(&text)?;
                    if value["type"] == response_type {
                        return Ok(value);
                    }
                    anyhow::ensure!(
                        value["type"] != "error"
                            && value["type"] != "socialError"
                            && value["type"] != "authenticationRenewalFailed",
                        "fixture request rejected",
                    );
                }
            }
            anyhow::bail!("connection closed before fixture response")
        })
        .await?
    }

    /// Sends one frame without waiting for its answer; [`Self::next_message`]
    /// reads whatever the server says next, an error frame included.
    pub(super) async fn send(&mut self, message: serde_json::Value) -> anyhow::Result<()> {
        self.peer
            .send(PeerMessage::Text(message.to_string().into()))
            .await?;
        Ok(())
    }

    pub(super) async fn next_message(&mut self) -> anyhow::Result<serde_json::Value> {
        tokio::time::timeout(Duration::from_secs(3), async {
            while let Some(message) = self.peer.next().await {
                if let PeerMessage::Text(text) = message? {
                    return Ok(serde_json::from_str(&text)?);
                }
            }
            anyhow::bail!("connection closed before fixture event")
        })
        .await?
    }

    /// Polling tungstenite drives its automatic protocol Pong, as browsers do.
    /// No application request is sent during this observation window.
    pub(super) async fn observe_alive(&mut self, duration: Duration) -> anyhow::Result<usize> {
        let deadline = tokio::time::Instant::now() + duration;
        let mut pings = 0;
        loop {
            tokio::select! {
                biased;
                _ = tokio::time::sleep_until(deadline) => return Ok(pings),
                message = self.peer.next() => match message {
                    Some(Ok(PeerMessage::Ping(_))) => pings += 1,
                    Some(Ok(PeerMessage::Close(_))) | None => anyhow::bail!("quiet connection closed"),
                    Some(Err(error)) => return Err(error.into()),
                    Some(Ok(_)) => {},
                },
            }
        }
    }

    async fn wait_for_completion(&mut self) -> bool {
        if !self.did_complete {
            self.did_complete = matches!(
                tokio::time::timeout(TEST_IDLE * 3, self.completed.recv()).await,
                Ok(Some(()))
            );
        }
        self.did_complete
    }

    pub(super) async fn finish(mut self) {
        self.manager.drain_signal().begin_draining();
        self.grace.close();
        assert!(
            self.wait_for_completion().await,
            "connection task must settle"
        );
        self.manager.shutdown().await.unwrap();
        self.manager.media_server().shutdown().await.unwrap();
        self.server.abort();
        let _ = (&mut self.server.0).await;
        assert!(
            self.metrics
                .render_prometheus(0, 0, 0)
                .contains("simplestchat_connections_active 0\n")
        );
    }
}

#[tokio::test]
async fn quiet_joined_socket_survives_multiple_idle_windows() {
    let mut fixture = Fixture::new().await;
    fixture.join().await.unwrap();
    let observed = fixture.observe_alive(TEST_IDLE * 3).await;
    fixture.finish().await;
    assert!(
        observed.is_ok(),
        "a responsive joined socket must remain live: {observed:?}"
    );
    assert!(
        observed.unwrap() >= 3,
        "server must send protocol heartbeats"
    );
}

pub(super) async fn install_lobby(
    fixture: &Fixture,
) -> (
    ParticipantId,
    mpsc::Sender<crate::OutboundJson>,
    mpsc::Receiver<crate::OutboundJson>,
) {
    let (owner_sender, owner_receiver) = mpsc::channel(16);
    let owner = ParticipantId::random();
    fixture
        .manager
        .add_participant(
            &rid("heartbeat-test"),
            owner,
            "Owner".into(),
            owner_sender.clone(),
            false,
            Arc::new(AtomicBool::new(false)),
            None,
            "test-owner-token",
            None,
            None,
        )
        .await
        .unwrap();
    let room = fixture
        .manager
        .room_for_connection_tests(&rid("heartbeat-test"));
    room.write().await.settings = Some(settings::RoomSettings {
        id: rid("heartbeat-test"),
        owner_id: UserId::from(Uuid::nil()),
        display_name: "Heartbeat fixture".into(),
        name_style: Default::default(),
        topic_style: Default::default(),
        history_retention_days: 0,
        password_protected: false,
        require_registration: false,
        max_participants: None,
        max_broadcasters: None,
        allow_screen_sharing: true,
        allow_chat: true,
        allow_video: true,
        moderated: false,
        invite_only: false,
        secret: false,
        lobby_enabled: true,
        push_to_talk: false,
        guests_allowed: true,
        guests_can_broadcast: true,
        topic: None,
    });
    (owner, owner_sender, owner_receiver)
}

#[tokio::test]
async fn quiet_lobby_socket_survives_without_gaining_room_admission() {
    let mut fixture = Fixture::new().await;
    let (_owner, _sender, _receiver) = install_lobby(&fixture).await;
    let room = fixture
        .manager
        .room_for_connection_tests(&rid("heartbeat-test"));
    let joined = fixture.join().await.unwrap();
    let observed = fixture.observe_alive(TEST_IDLE * 3).await;
    let room_state = room.read().await;
    let membership = (room_state.participants.len(), room_state.lobby.len());
    drop(room_state);
    fixture.finish().await;
    assert_eq!(joined["type"], "lobbyWaiting");
    assert!(
        observed.is_ok(),
        "waiting lobby members remain live: {observed:?}"
    );
    assert!(observed.unwrap() >= 3);
    assert_eq!(membership, (1, 1), "heartbeat cannot admit a lobby member");
}

async fn next_event(observer: &mut mpsc::UnboundedReceiver<MembershipEvent>) -> MembershipEvent {
    tokio::time::timeout(Duration::from_secs(3), observer.recv())
        .await
        .unwrap()
        .unwrap()
}

#[tokio::test]
async fn admission_before_join_returns_rebinds_bandwidth_and_preserves_grace() {
    let (events, mut observer) = mpsc::unbounded_channel();
    let mut fixture = Fixture::with_membership_events(None, None, None, Some(events)).await;
    let (moderator, moderator_sender, _receiver) = install_lobby(&fixture).await;
    let joined = fixture
        .request(
            serde_json::json!({
                "type":"joinRoom", "roomId":"first-room", "participantName":"Viewer"
            }),
            "roomJoined",
        )
        .await
        .unwrap();
    let id = joined_id(&joined);
    fixture
        .request(
            serde_json::json!({"type":"createRecvTransport"}),
            "transportCreated",
        )
        .await
        .unwrap();
    let MembershipEvent::Stats(first_sender) = next_event(&mut observer).await else {
        panic!("first membership did not own bandwidth statistics");
    };

    fixture.observe_alive(Duration::from_secs(1)).await.unwrap();
    let waiting = fixture.join().await.unwrap();
    assert_eq!(waiting["type"], "lobbyWaiting");
    let MembershipEvent::Registered(resume) = next_event(&mut observer).await else {
        panic!("waiting membership started bandwidth statistics");
    };
    let room = rid("heartbeat-test");
    fixture
        .manager
        .admit_from_lobby(&room, &moderator, &moderator_sender, &id)
        .await
        .unwrap();
    resume.send(()).unwrap();
    let joined = loop {
        let message = fixture.next_message().await.unwrap();
        if message["type"] == "roomJoined" {
            break message;
        }
    };
    let token = joined["reconnectToken"].as_str().unwrap();
    let transport = fixture
        .request(
            serde_json::json!({"type":"createRecvTransport"}),
            "transportCreated",
        )
        .await
        .unwrap();
    let MembershipEvent::Stats(second_sender) = next_event(&mut observer).await else {
        panic!("admitted membership did not own bandwidth statistics");
    };
    assert!(!first_sender.same_channel(&second_sender));
    tokio::time::timeout(Duration::from_secs(2), first_sender.closed())
        .await
        .unwrap();
    second_sender
        .send(crate::media::types::ReceiveBandwidthEstimate {
            transport_id: serde_json::from_value(transport["transportId"].clone()).unwrap(),
            bitrate: 200_000,
        })
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_secs(15), async {
        while let Some(event) = fixture.peer.next().await {
            if let PeerMessage::Text(text) = event.unwrap() {
                let frame: serde_json::Value = serde_json::from_str(&text).unwrap();
                if frame["type"] == "connectionStats" {
                    assert_eq!(frame["availableBitrate"], 200_000);
                    return;
                }
            }
        }
        panic!("socket closed before current receiver statistics");
    })
    .await
    .unwrap();
    fixture.peer.close(None).await.unwrap();
    assert!(fixture.wait_for_completion().await);
    let retained = fixture
        .grace
        .remove_if_token_matches(&room, &id, token, None)
        .expect("admitted socket owns reconnect grace");
    retained.timer.abort();
    fixture.finish().await;
}

#[tokio::test]
async fn receiver_command_observed_while_waiting_cannot_create_an_unsubscribed_transport() {
    let (events, mut observer) = mpsc::unbounded_channel();
    let mut fixture = Fixture::with_membership_events(None, None, None, Some(events)).await;
    let (moderator, sender, _receiver) = install_lobby(&fixture).await;
    assert_eq!(fixture.join().await.unwrap()["type"], "lobbyWaiting");
    let MembershipEvent::Registered(resume) = next_event(&mut observer).await else {
        panic!("expected lobby registration");
    };
    resume.send(()).unwrap();
    fixture
        .send(serde_json::json!({"type":"createRecvTransport", "requestId":"before"}))
        .await
        .unwrap();
    let MembershipEvent::WaitingReceiver(resume) = next_event(&mut observer).await else {
        panic!("expected receiver to sample the waiting membership");
    };
    let room = rid("heartbeat-test");
    let state = fixture.manager.room_for_connection_tests(&room);
    let id = *state.read().await.lobby.keys().next().unwrap();
    fixture
        .manager
        .admit_from_lobby(&room, &moderator, &sender, &id)
        .await
        .unwrap();
    resume.send(()).unwrap();
    loop {
        let response = fixture.next_message().await.unwrap();
        if response["requestId"] == "before" {
            assert_eq!(response["type"], "error");
            assert_eq!(
                response["message"],
                "Cannot perform this action while waiting in lobby"
            );
            break;
        }
    }
    let transports = fixture.manager.media_server().transport_manager();
    assert_eq!(transports.bwe_subscriptions(), 0);
    fixture
        .request(
            serde_json::json!({"type":"createRecvTransport", "requestId":"after"}),
            "transportCreated",
        )
        .await
        .unwrap();
    assert_eq!(transports.bwe_subscriptions(), 1);
    fixture.finish().await;
}

#[test]
fn production_liveness_policy_remains_bounded_and_fixed() {
    let timing = ConnectionTiming::default();
    assert_eq!(timing.idle_timeout, Duration::from_secs(300));
    assert_eq!(timing.heartbeat_interval, Duration::from_secs(30));
    assert!(timing.membership_timeout < timing.heartbeat_interval);
}

#[tokio::test]
async fn unjoined_socket_receives_no_heartbeat_and_expires() {
    let mut fixture = Fixture::new().await;
    let first = tokio::time::timeout(TEST_IDLE * 3, fixture.peer.next()).await;
    fixture.finish().await;
    assert!(matches!(first, Ok(None | Some(Err(_)))));
}

#[tokio::test]
async fn outbound_heartbeats_do_not_keep_a_nonresponding_peer_alive() {
    let mut fixture = Fixture::new().await;
    fixture.join().await.unwrap();
    // Deliberately do not poll the peer: tungstenite cannot send an automatic
    // Pong until it reads Ping. Server writes alone must not renew its lease.
    let completed = fixture.wait_for_completion().await;
    let counters = fixture.metrics.render_prometheus(0, 0, 0);
    fixture.finish().await;
    assert!(completed, "unanswered heartbeats must not renew idle time");
    assert!(counters.contains("simplestchat_messages_received_total 1\n"));
}

#[tokio::test]
async fn leaving_room_stops_heartbeat_renewal() {
    let mut fixture = Fixture::new().await;
    fixture.join().await.unwrap();
    fixture
        .send(serde_json::json!({"type": "leaveRoom"}))
        .await
        .unwrap();
    let observed = fixture.observe_alive(TEST_IDLE * 3).await;
    let remaining = fixture
        .manager
        .try_total_participant_count()
        .await
        .expect("no room is write-locked");
    fixture.finish().await;
    assert!(
        observed.is_err(),
        "left sockets retain the ordinary idle cutoff"
    );
    assert_eq!(remaining, 0);
}

#[tokio::test]
async fn authoritative_removal_stops_heartbeat_despite_stale_local_room() {
    let mut fixture = Fixture::new().await;
    let joined = fixture.join().await.unwrap();
    fixture
        .manager
        .remove_participant(&rid("heartbeat-test"), &joined_id(&joined))
        .await
        .unwrap();
    let observed = fixture.observe_alive(TEST_IDLE * 3).await;
    fixture.finish().await;
    assert!(
        observed.is_err(),
        "removed membership cannot grant heartbeats"
    );
}

#[tokio::test]
async fn sender_rebind_stops_heartbeat_for_the_superseded_socket() {
    let mut fixture = Fixture::new().await;
    let joined = fixture.join().await.unwrap();
    let id = &joined_id(&joined);
    let room = fixture
        .manager
        .room_for_connection_tests(&rid("heartbeat-test"));
    let old_sender = room.read().await.participants[id].sender.clone();
    let (new_sender, _new_receiver) = mpsc::channel(16);
    assert!(
        fixture
            .manager
            .rebind_participant_sender(
                &rid("heartbeat-test"),
                id,
                None,
                &old_sender,
                new_sender.clone()
            )
            .await
            .unwrap()
    );
    let observed = fixture.observe_alive(TEST_IDLE * 3).await;
    let still_bound = fixture
        .manager
        .is_bound_participant(&rid("heartbeat-test"), id, &new_sender)
        .await;
    fixture.finish().await;
    assert!(observed.is_err(), "a stale sender cannot grant heartbeats");
    assert!(
        still_bound,
        "old socket cleanup must preserve the rebound sender"
    );
}

#[tokio::test]
async fn membership_lock_contention_does_not_extend_the_idle_deadline() {
    let mut fixture = Fixture::new().await;
    fixture.join().await.unwrap();
    let room = fixture
        .manager
        .room_for_connection_tests(&rid("heartbeat-test"));
    let held = room.write().await;
    let observed = fixture.observe_alive(TEST_IDLE * 3).await;
    drop(held);
    fixture.finish().await;
    assert!(
        observed.is_err(),
        "membership lookup must have a short deadline"
    );
}

#[tokio::test]
async fn drain_finishes_while_room_membership_is_locked() {
    let mut fixture = Fixture::new().await;
    fixture.join().await.unwrap();
    let room = fixture
        .manager
        .room_for_connection_tests(&rid("heartbeat-test"));
    let held = room.write().await;
    fixture.manager.drain_signal().begin_draining();
    let completed = fixture.wait_for_completion().await;
    drop(held);
    fixture.finish().await;
    assert!(completed, "drain must not wait for the membership lock");
}

#[tokio::test]
async fn heartbeat_control_writes_do_not_change_application_write_counters() {
    let metrics = ServerMetrics::new();
    let mut successful = futures_util::sink::drain();
    write_message(
        &mut successful,
        Message::Ping(bytes::Bytes::new()),
        &metrics,
        None,
        tokio::time::Instant::now() + Duration::from_secs(1),
        OperationKind::SocketWrite,
    )
    .await
    .unwrap();
    let mut failed = Box::pin(futures_util::sink::unfold((), |(), _: Message| async {
        Err::<(), ()>(())
    }));
    assert!(
        write_message(
            &mut failed,
            Message::Ping(bytes::Bytes::new()),
            &metrics,
            None,
            tokio::time::Instant::now() + Duration::from_secs(1),
            OperationKind::SocketWrite
        )
        .await
        .is_err()
    );
    let mut stalled = Box::pin(futures_util::sink::unfold((), |(), _: Message| {
        std::future::pending::<Result<(), ()>>()
    }));
    assert!(
        write_message(
            &mut stalled,
            Message::Ping(bytes::Bytes::new()),
            &metrics,
            None,
            tokio::time::Instant::now(),
            OperationKind::SocketWrite
        )
        .await
        .is_err()
    );
    let counters = metrics.render_prometheus(0, 0, 0);
    assert!(counters.contains("simplestchat_messages_sent_total 0\n"));
    assert!(counters.contains("simplestchat_message_send_failed_total 0\n"));
}

#[tokio::test]
async fn expired_or_unverifiable_account_cannot_receive_heartbeats() {
    for expires_at in [
        chrono::DateTime::UNIX_EPOCH,
        chrono::DateTime::<chrono::Utc>::MAX_UTC,
    ] {
        let mut fixture = Fixture::with_principal(Some(Principal {
            user: UserId::random(),
            sid: uuid::Uuid::new_v4(),
            auth_version: 0,
            expires_at,
        }))
        .await;
        let first = tokio::time::timeout(TEST_IDLE, fixture.peer.next()).await;
        fixture.finish().await;
        assert!(
            matches!(first, Ok(None | Some(Err(_)))),
            "credential checks precede heartbeat work"
        );
    }
}

#[tokio::test]
async fn renewal_transport_loss_and_drain_do_not_invalidate_credentials() {
    let fixture = Fixture::new().await;
    let principal = Principal {
        user: UserId::random(),
        sid: Uuid::new_v4(),
        auth_version: 0,
        expires_at: chrono::Utc::now() + chrono::TimeDelta::minutes(15),
    };
    let token = serde_json::from_value(serde_json::json!("A".repeat(43))).unwrap();
    let authenticator = RenewalAuthenticator::new(Arc::new(Semaphore::new(1)));
    let (_notices, mut revocations) = broadcast::channel(4);
    let (closed_sender, closed_receiver) = mpsc::channel(1);
    drop(closed_receiver);
    let drain = fixture.manager.drain_signal();
    let lost_transport = renew_authentication(
        &authenticator,
        &principal,
        &token,
        None,
        &mut revocations,
        &drain,
        &closed_sender,
    )
    .await;
    let (live_sender, _live_receiver) = mpsc::channel(1);
    drain.begin_draining();
    let draining = renew_authentication(
        &authenticator,
        &principal,
        &token,
        None,
        &mut revocations,
        &drain,
        &live_sender,
    )
    .await;
    fixture.finish().await;
    assert!(matches!(lost_transport, RenewalOutcome::Interrupted));
    assert!(matches!(draining, RenewalOutcome::Interrupted));
}

#[tokio::test]
#[ignore = "requires TEST_DATABASE_URL pointing to a migrated disposable PostgreSQL database"]
async fn authenticated_renewal_keeps_socket_and_membership_across_original_expiry() {
    let pool = disposable_account_pool().await;
    let email = format!("renewal-{}@example.test", Uuid::new_v4());
    let account_id: Uuid = sqlx::query_scalar(
        "INSERT INTO users (email, display_name, password_hash) VALUES ($1, 'Renewal fixture', 'unused-fixture-hash') RETURNING id",
    ).bind(email).fetch_one(&pool).await.unwrap();
    let session_id = crate::auth::session::create_session(
        &pool,
        &account_id,
        &crate::auth::session::generate_refresh_token().unwrap(),
    )
    .await
    .unwrap();
    let mut original = crate::auth::access_tokens::fixtures::principal(&pool, session_id).await;
    // Only this private handler fixture uses a short original credential. The
    // renewal passes the production token validator against the session row.
    original.expires_at = chrono::Utc::now() + chrono::TimeDelta::seconds(6);
    let original_expiry = u64::try_from(original.expires_at.timestamp()).unwrap();
    let mut fixture = Fixture::with_authentication(
        Some(original),
        Some(pool.clone()),
        Some(RenewalAuthenticator::new(Arc::new(Semaphore::new(1)))),
    )
    .await;
    let observed =
        async {
            let joined = fixture.join().await?;
            anyhow::ensure!(joined["type"] == "roomJoined", "fixture was not admitted");
            let participant_id = ParticipantId::from(account_id);
            let room = fixture
                .manager
                .room_for_connection_tests(&rid("heartbeat-test"));
            let before = room.read().await.participants[&participant_id].clone();
            // A second tab's refresh: a new token for the same session.
            let token = crate::auth::access_tokens::fixtures::issue(&pool, session_id).await;
            let renewed = fixture.request(serde_json::json!({
            "type": "renewAuthentication", "requestId": "renewal-fixture-1", "token": token,
        }), "authenticationRenewed").await?;
            anyhow::ensure!(
                renewed["requestId"] == "renewal-fixture-1",
                "correlation changed"
            );
            anyhow::ensure!(
                renewed["expiresAt"]
                    .as_u64()
                    .is_some_and(|exp| exp > original_expiry),
                "expiry did not advance"
            );
            fixture
                .observe_alive(Duration::from_secs(
                    original_expiry.saturating_sub(
                        u64::try_from(chrono::Utc::now().timestamp()).unwrap_or(u64::MAX),
                    ) + 1,
                ))
                .await?;
            let after = room.read().await.participants[&participant_id].clone();
            anyhow::ensure!(
                before.media_session_id == after.media_session_id,
                "membership was replaced"
            );
            anyhow::ensure!(
                before.sender.same_channel(&after.sender),
                "socket ownership changed"
            );
            anyhow::ensure!(
                before.role == after.role && after.authenticated,
                "membership identity changed"
            );
            anyhow::ensure!(
                fixture.grace.inner.read().is_empty(),
                "renewal entered reconnect grace"
            );
            let snapshot = fixture
                .request(
                    serde_json::json!({
                        "type": "getRoomSnapshot", "requestId": "after-original-expiry",
                    }),
                    "socialResponse",
                )
                .await?;
            anyhow::ensure!(
                snapshot["requestId"] == "after-original-expiry",
                "post-expiry signaling failed"
            );
            anyhow::ensure!(
                snapshot["action"] == "getRoomSnapshot",
                "snapshot action changed"
            );
            anyhow::ensure!(
                fixture
                    .metrics
                    .render_prometheus(0, 0, 0)
                    .contains("simplestchat_connections_active 1\n"),
                "connection was replaced"
            );
            Ok::<(), anyhow::Error>(())
        }
        .await;
    fixture.finish().await;
    sqlx::query("DELETE FROM users WHERE id = $1")
        .bind(account_id)
        .execute(&pool)
        .await
        .unwrap();
    pool.close().await;
    assert!(
        observed.is_ok(),
        "same-socket renewal must preserve live membership: {observed:?}"
    );
}

#[tokio::test]
#[ignore = "requires TEST_DATABASE_URL pointing to a migrated disposable PostgreSQL database"]
async fn an_ended_session_closes_its_socket_at_the_hubs_notice() {
    let pool = disposable_account_pool().await;
    let email = format!("revalidation-{}@example.test", Uuid::new_v4());
    let account_id: Uuid = sqlx::query_scalar(
        "INSERT INTO users (email, display_name) VALUES ($1, 'Notice fixture') RETURNING id",
    )
    .bind(email)
    .fetch_one(&pool)
    .await
    .unwrap();
    let refresh = crate::auth::session::generate_refresh_token().unwrap();
    let session_id = crate::auth::session::create_session(&pool, &account_id, &refresh)
        .await
        .unwrap();
    let principal = crate::auth::access_tokens::fixtures::principal(&pool, session_id).await;
    let mut fixture = Fixture::with_authentication(Some(principal), Some(pool.clone()), None).await;
    let observed = async {
        let joined = fixture.join().await?;
        anyhow::ensure!(joined["type"] == "roomJoined", "fixture was not admitted");
        // Let the socket's first account check settle; the next periodic one is
        // five seconds after it.
        fixture.observe_alive(Duration::from_millis(200)).await?;
        crate::auth::session::delete_session_by_token(&pool, &refresh.raw, None)
            .await
            .map_err(|_| anyhow::anyhow!("the fixture session could not be ended"))?;
        fixture
            .manager
            .account_updates()
            .revalidate(UserId::from(account_id));
        anyhow::ensure!(
            fixture
                .observe_alive(Duration::from_millis(1500))
                .await
                .is_err(),
            "the socket outlived its ended session past the hub's notice"
        );
        Ok::<(), anyhow::Error>(())
    }
    .await;
    fixture.finish().await;
    sqlx::query("DELETE FROM users WHERE id = $1")
        .bind(account_id)
        .execute(&pool)
        .await
        .unwrap();
    pool.close().await;
    assert!(observed.is_ok(), "{observed:?}");
}

fn joined_id(joined: &serde_json::Value) -> ParticipantId {
    joined["participantId"]
        .as_str()
        .expect("joined message names the participant")
        .parse()
        .expect("participant identifier is a UUID")
}
