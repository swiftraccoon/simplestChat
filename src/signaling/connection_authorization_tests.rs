//! Invoke the real dispatcher directly with fixed, decoded benign commands.
//! No network client, media traffic, mutation campaign, or fuzz loop is involved.

use super::super::authorization_tests::manifest;
use super::*;
use crate::ids::fixtures::rid;
use crate::ids::{ParticipantId, RoomId};

#[path = "connection_secret_canary_tests.rs"]
mod secret_canary_tests;

#[tokio::test]
#[ignore = "requires migrated disposable TEST_DATABASE_URL and mediasoup worker"]
async fn authenticated_join_uses_requested_room_name_without_changing_identity() {
    use crate::room::roles::Role;
    use futures_util::FutureExt;
    use std::panic::AssertUnwindSafe;

    let pool = super::heartbeat_tests::disposable_account_pool().await;
    let metrics = ServerMetrics::new();
    let manager = Arc::new(
        RoomManager::new_for_connection_tests_with_pool(metrics.clone(), Some(pool.clone())).await,
    );
    let mut accounts = Vec::new();
    for _ in 0..2 {
        let account: Uuid = sqlx::query_scalar(
            "INSERT INTO users(email,display_name) VALUES($1,'Account profile name') RETURNING id",
        )
        .bind(format!("{}@connection-names.invalid", Uuid::new_v4()))
        .fetch_one(&pool)
        .await
        .unwrap();
        accounts.push(account);
    }
    let room_id = rid(&format!("account-names-{}", Uuid::new_v4()));
    let outcome = AssertUnwindSafe(async {
        let mut participants = Vec::new();
        for (index, settled_name) in ["Room nickname", "Room nickname (2)"]
            .into_iter()
            .enumerate()
        {
            let participant = ParticipantId::from(accounts[index]);
            let (sender, mut receiver) = mpsc::channel(128);
            let mut room = None;
            let mut reconnect = String::new();
            let lobby = Arc::new(AtomicBool::new(false));
            let reply = ReplySender {
                metrics: &metrics,
                sender: &sender,
                request_id: None,
            };
            let join = ClientMessage::JoinRoom {
                room_id: room_id.clone(),
                participant_name: "Room nickname".into(),
                password: None,
                chat_style: None,
            };
            handle_client_message(
                &join,
                Dispatch {
                    participant_id: &participant,
                    current_room_id: &mut room,
                    in_lobby: &lobby,
                    reply: &reply,
                    room_manager: &manager,
                    turn_config: &None,
                    reconnect_token: &mut reconnect,
                    stats: &mut None,
                    is_authenticated: true,
                    client_ip: None,
                },
            )
            .await
            .unwrap();
            assert_eq!(room.as_ref(), Some(&room_id));
            let state = manager.room_for_connection_tests(&room_id);
            let state = state.read().await;
            let joined = &state.participants[&participant];
            assert_eq!(joined.id, participant);
            assert_eq!(joined.name, settled_name);
            assert!(joined.authenticated);
            assert_eq!(
                joined.role,
                if index == 0 { Role::Owner } else { Role::User }
            );
            let response: serde_json::Value =
                serde_json::from_str(&receiver.try_recv().unwrap()).unwrap();
            assert_eq!(response["type"], "roomJoined");
            assert_eq!(response["yourName"], settled_name);
            assert_eq!(response["participantId"], participant.to_string());
            participants.push((sender, receiver));
        }
        let profiles: Vec<String> =
            sqlx::query_scalar("SELECT display_name FROM users WHERE id=ANY($1)")
                .bind(&accounts)
                .fetch_all(&pool)
                .await
                .unwrap();
        assert_eq!(profiles, ["Account profile name", "Account profile name"]);
    })
    .catch_unwind()
    .await;
    manager.shutdown().await.unwrap();
    manager.media_server().shutdown().await.unwrap();
    sqlx::query("DELETE FROM users WHERE id=ANY($1)")
        .bind(accounts)
        .execute(&pool)
        .await
        .unwrap();
    pool.close().await;
    if let Err(panic) = outcome {
        std::panic::resume_unwind(panic);
    }
}

#[tokio::test]
async fn authenticated_join_validates_the_requested_room_name() {
    let metrics = ServerMetrics::new();
    let manager = Arc::new(RoomManager::new_for_connection_tests(metrics.clone()).await);
    let (sender, mut receiver) = mpsc::channel(8);
    let reply = ReplySender {
        metrics: &metrics,
        sender: &sender,
        request_id: None,
    };
    let participant = ParticipantId::random();
    let lobby = Arc::new(AtomicBool::new(false));
    let mut room = None;
    let mut reconnect = "unchanged".to_string();
    for name in [
        "",
        " ",
        "You",
        "Ｙｏｕ",
        "hidden\u{202e}name",
        &"a".repeat(65),
    ] {
        let join = ClientMessage::JoinRoom {
            room_id: rid("account-names"),
            participant_name: name.to_string(),
            password: None,
            chat_style: None,
        };
        let error = handle_client_message(
            &join,
            Dispatch {
                participant_id: &participant,
                current_room_id: &mut room,
                in_lobby: &lobby,
                reply: &reply,
                room_manager: &manager,
                turn_config: &None,
                reconnect_token: &mut reconnect,
                stats: &mut None,
                is_authenticated: true,
                client_ip: None,
            },
        )
        .await
        .unwrap_err();
        assert!(error.to_string().starts_with("Name must be 1-64 bytes"));
        assert!(room.is_none());
        assert_eq!(reconnect, "unchanged");
        assert!(receiver.try_recv().is_err());
    }
    manager.drain_signal().begin_draining();
}

#[tokio::test]
async fn authorization_dispatch_rejects_every_room_operation_after_sender_or_membership_changes() {
    let metrics = ServerMetrics::new();
    let manager = Arc::new(RoomManager::new_for_connection_tests(metrics.clone()).await);
    let (sender, mut receiver) = mpsc::channel(128);
    let (other_sender, mut other_receiver) = mpsc::channel(8);
    let participant = ParticipantId::random();
    let lobby = Arc::new(AtomicBool::new(false));
    let mut room = None;
    let mut reconnect = Uuid::new_v4().to_string();
    let reply = ReplySender {
        metrics: &metrics,
        sender: &sender,
        request_id: Some("policy"),
    };
    let join = serde_json::from_value(serde_json::json!({"type":"joinRoom", "roomId":"policy-room", "participantName":"Policy fixture"})).unwrap();
    handle_client_message(
        &join,
        Dispatch {
            participant_id: &participant,
            current_room_id: &mut room,
            in_lobby: &lobby,
            reply: &reply,
            room_manager: &manager,
            turn_config: &None,
            reconnect_token: &mut reconnect,
            stats: &mut None,
            is_authenticated: false,
            client_ip: None,
        },
    )
    .await
    .unwrap();
    assert_eq!(room.as_ref().map(RoomId::as_str), Some("policy-room"));
    assert!(
        manager
            .is_bound_participant(&rid("policy-room"), &participant, &sender)
            .await
    );
    while receiver.try_recv().is_ok() {}
    let operations = manifest().websocket;
    for removed in [false, true] {
        if removed {
            manager
                .remove_participant_for_sender(&rid("policy-room"), &participant, &sender)
                .await
                .unwrap();
        }
        let reply = ReplySender {
            metrics: &metrics,
            sender: if removed { &sender } else { &other_sender },
            request_id: Some("policy"),
        };
        for row in operations
            .iter()
            .filter(|row| row.boundary == "room-membership")
        {
            let message = serde_json::from_value(row.body.clone()).unwrap();
            let error = handle_client_message(
                &message,
                Dispatch {
                    participant_id: &participant,
                    current_room_id: &mut room,
                    in_lobby: &lobby,
                    reply: &reply,
                    room_manager: &manager,
                    turn_config: &None,
                    reconnect_token: &mut reconnect,
                    stats: &mut None,
                    is_authenticated: false,
                    client_ip: None,
                },
            )
            .await
            .unwrap_err();
            assert_eq!(
                error.to_string(),
                "Participant is no longer in this room",
                "{} removed={removed}",
                row.operation
            );
            assert_eq!(room.as_ref().map(RoomId::as_str), Some("policy-room"));
        }
    }
    assert!(
        other_receiver.try_recv().is_err(),
        "denied commands cannot emit a success reply"
    );
    manager.drain_signal().begin_draining();
}

#[tokio::test]
async fn authorization_dispatch_lobby_policy_covers_every_decoded_operation() {
    let mut socket = heartbeat_tests::Fixture::new().await;
    let (_moderator, _moderator_sender, _receiver) = heartbeat_tests::install_lobby(&socket).await;
    let waiting = socket.join().await.unwrap();
    assert_eq!(waiting["type"], "lobbyWaiting");
    let room_id = rid("heartbeat-test");
    let state = socket.manager.room_for_connection_tests(&room_id);
    let (participant, sender, lobby) = {
        let room = state.read().await;
        let entry = room.lobby.values().next().unwrap();
        (
            entry.participant_id,
            entry.sender.clone(),
            entry.in_lobby_flag.clone(),
        )
    };
    let metrics = ServerMetrics::new();
    let reply = ReplySender {
        metrics: &metrics,
        sender: &sender,
        request_id: Some("policy"),
    };
    let mut room = Some(room_id);
    let mut reconnect = Uuid::new_v4().to_string();
    let mut join = None;
    let mut leave = None;
    for row in manifest().websocket {
        match row.lobby.as_str() {
            "socket-authentication" => {
                assert_eq!(row.boundary, "current-session-renewal");
                continue;
            }
            "socket-reconnect" => {
                assert_eq!(row.variant, "Reconnect");
                let result = socket.request(row.body, "reconnectResult").await.unwrap();
                assert_eq!(result["success"], false);
                continue;
            }
            "allow" => {
                match row.variant.as_str() {
                    "JoinRoom" => join = Some(row.body),
                    "LeaveRoom" => leave = Some(row.body),
                    other => panic!("unexercised waiting-room allowance: {other}"),
                }
                continue;
            }
            "deny" => {}
            _ => panic!("unreviewed lobby policy"),
        }
        let message = serde_json::from_value(row.body).unwrap();
        let error = handle_client_message(
            &message,
            Dispatch {
                participant_id: &participant,
                current_room_id: &mut room,
                in_lobby: &lobby,
                reply: &reply,
                room_manager: &socket.manager,
                turn_config: &None,
                reconnect_token: &mut reconnect,
                stats: &mut None,
                is_authenticated: false,
                client_ip: None,
            },
        )
        .await
        .unwrap_err();
        assert_eq!(
            error.to_string(),
            "Cannot perform this action while waiting in lobby",
            "{}",
            row.operation
        );
    }
    socket.observe_alive(Duration::from_secs(1)).await.unwrap();
    socket
        .send(leave.expect("leave is allowed while waiting"))
        .await
        .unwrap();
    socket
        .send(serde_json::json!({"type":"getRouterRtpCapabilities"}))
        .await
        .unwrap();
    let refusal = socket.next_message().await.unwrap();
    assert_eq!(refusal["message"], "Not in a room");
    assert!(state.read().await.lobby.is_empty());
    assert_eq!(socket.join().await.unwrap()["type"], "lobbyWaiting");
    socket.observe_alive(Duration::from_secs(1)).await.unwrap();
    let joined = socket
        .request(join.expect("join is allowed while waiting"), "roomJoined")
        .await
        .unwrap();
    assert_eq!(joined["participantId"], participant.to_string());
    assert!(state.read().await.lobby.is_empty());
    socket.finish().await;
}

#[tokio::test]
async fn authorization_dispatch_moderation_checks_actor_and_target_roles() {
    use crate::room::roles::Role::{self, *};
    let metrics = ServerMetrics::new();
    let manager = Arc::new(RoomManager::new_for_connection_tests(metrics.clone()).await);
    let mut participants = Vec::new();
    for name in ["Actor", "Target"] {
        let (sender, receiver) = mpsc::channel(128);
        let id = ParticipantId::random();
        let mut room = None;
        let reply = ReplySender {
            metrics: &metrics,
            sender: &sender,
            request_id: None,
        };
        let message = serde_json::from_value(
            serde_json::json!({"type":"joinRoom", "roomId":"policy-roles", "participantName":name}),
        )
        .unwrap();
        handle_client_message(
            &message,
            Dispatch {
                participant_id: &id,
                current_room_id: &mut room,
                in_lobby: &Arc::new(AtomicBool::new(false)),
                reply: &reply,
                room_manager: &manager,
                turn_config: &None,
                reconnect_token: &mut Uuid::new_v4().to_string(),
                stats: &mut None,
                is_authenticated: false,
                client_ip: None,
            },
        )
        .await
        .unwrap();
        participants.push((id, sender, receiver));
    }
    let room = manager.room_for_connection_tests(&rid("policy-roles"));
    let roles = [Guest, User, Member, Moderator, Admin, Owner];
    let targets: [&[Role]; 6] = [
        &[],
        &[],
        &[],
        &[Guest, User, Member],
        &[Guest, User, Member, Moderator],
        &[Guest, User, Member, Moderator, Admin],
    ];
    let (actor, sender, _) = &participants[0];
    let target = &participants[1].0;
    let reply = ReplySender {
        metrics: &metrics,
        sender,
        request_id: None,
    };
    for (index, role) in roles.into_iter().enumerate() {
        for target_role in roles {
            {
                let mut state = room.write().await;
                state.participants.get_mut(actor).unwrap().role = role;
                state.participants.get_mut(target).unwrap().role = target_role;
            }
            // Both are successful no-ops when allowed: no media to close and
            // an unchanged role. This tests permission order without spending
            // the production administration rate bucket or weakening it.
            for message in [
                ClientMessage::CloseCam {
                    request_id: "policy".into(),
                    target_participant_id: *target,
                },
                ClientMessage::SetRole {
                    request_id: "policy".into(),
                    target_participant_id: *target,
                    role: target_role,
                },
            ] {
                let result = handle_client_message(
                    &message,
                    Dispatch {
                        participant_id: actor,
                        current_room_id: &mut Some(rid("policy-roles")),
                        in_lobby: &Arc::new(AtomicBool::new(false)),
                        reply: &reply,
                        room_manager: &manager,
                        turn_config: &None,
                        reconnect_token: &mut String::new(),
                        stats: &mut None,
                        is_authenticated: false,
                        client_ip: None,
                    },
                )
                .await;
                assert_eq!(
                    result.is_ok(),
                    targets[index].contains(&target_role),
                    "{role:?} -> {target_role:?}: {result:?}"
                );
            }
            assert_eq!(
                room.read().await.participants.get(target).unwrap().role,
                target_role
            );
        }
        // Read-only moderation views have their own thresholds; they must not
        // inherit a generic "any moderator" assumption. Settings are Admin+.
        for (operation, permitted) in [
            ("listRoomBans", [false, false, false, false, true, true]),
            ("listRoomMembers", [false, false, false, true, true, true]),
            ("listRoomReports", [false, false, false, true, true, true]),
            (
                "listModerationEvents",
                [false, false, false, true, true, true],
            ),
            (
                "updateRoomSettings",
                [false, false, false, false, true, true],
            ),
            ("setTopic", [false, false, false, false, true, true]),
        ] {
            let row = manifest()
                .websocket
                .into_iter()
                .find(|row| row.operation == operation)
                .unwrap();
            let message = serde_json::from_value(row.body).unwrap();
            let result = handle_client_message(
                &message,
                Dispatch {
                    participant_id: actor,
                    current_room_id: &mut Some(rid("policy-roles")),
                    in_lobby: &Arc::new(AtomicBool::new(false)),
                    reply: &reply,
                    room_manager: &manager,
                    turn_config: &None,
                    reconnect_token: &mut String::new(),
                    stats: &mut None,
                    is_authenticated: false,
                    client_ip: None,
                },
            )
            .await;
            assert_eq!(
                result.is_ok(),
                permitted[index],
                "{role:?} {operation}: {result:?}"
            );
        }
    }
    manager.drain_signal().begin_draining();
}
