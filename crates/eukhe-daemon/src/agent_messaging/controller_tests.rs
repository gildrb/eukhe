//! The controller test battery (moved with its concern): family roster,
//! direct peer delivery, fallback, and observe families.

// ---------------------------------------------------------------------------
// Controller tests: family roster, direct peer delivery, fallback
// ---------------------------------------------------------------------------

use super::observe::summaries_from_roster;
use super::*;
use crate::protocol::{response_failure, response_success};
use crate::rlm_children::RlmChildIdentity;
use crate::supervisor_link::SupervisorLink;
use eukhe_core::agent_messaging::AgentMessageController;
use eukhe_types::platform::transport::bind_transport;
use serde_json::{json, Value};
use std::sync::Arc;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

/// A scripted JSONL supervisor: answers `list_agent_peers` with a roster,
/// `get_worker_peer_transport` per script, and `send_message` with a TS
/// receipt addressed to the requested target.
async fn spawn_fake_supervisor(
    socket: std::path::PathBuf,
    roster: Value,
    ticket_response: Option<Value>,
) -> Arc<std::sync::Mutex<Vec<Value>>> {
    let recorded = Arc::new(std::sync::Mutex::new(Vec::<Value>::new()));
    let listener = bind_transport(&socket, eukhe_bend::rules::fsmode::peer_verdict)
        .await
        .unwrap();
    let request_log = Arc::clone(&recorded);
    tokio::spawn(async move {
        loop {
            let Ok(stream) = listener.accept().await else {
                return;
            };
            let roster = roster.clone();
            let ticket_response = ticket_response.clone();
            let recorded = Arc::clone(&request_log);
            tokio::spawn(async move {
                let (reader, mut writer) = stream.split();
                let mut reader = BufReader::new(reader);
                writer
                    .write_all(
                        b"{\"type\":\"daemon_hello\",\"protocol\":{\"name\":\"eukhe.daemon\",\"version\":7}}\n",
                    )
                    .await
                    .unwrap();
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).await.unwrap() == 0 {
                        return;
                    }
                    let value: Value = serde_json::from_str(line.trim()).unwrap();
                    recorded.lock().unwrap().push(value.clone());
                    let id = value["id"].as_str().unwrap_or_default().to_string();
                    let command = value["command"].clone();
                    let command_type = command["type"].as_str().unwrap_or_default().to_string();
                    let response = match command_type.as_str() {
                        "list_agent_peers" => response_success(
                            Some(&id),
                            "list_agent_peers",
                            Some(json!({ "peers": roster["sessions"] })),
                        ),
                        "get_worker_peer_transport" => match ticket_response.clone() {
                            Some(ticket) => {
                                response_success(Some(&id), &command_type, Some(ticket))
                            }
                            None => response_failure(
                                Some(&id),
                                &command_type,
                                "Session worker does not support direct peer transport",
                                None,
                            ),
                        },
                        "send_message" => response_success(
                            Some(&id),
                            "send_message",
                            Some(json!({
                                "id": "agentmsg_direct",
                                "source": "agent_message",
                                "target": {
                                    "activeSessionId": command["targetActiveSessionId"].clone(),
                                    "sessionId": "sess-b",
                                    "runtimeKind": "top-level",
                                },
                                "message": command["message"].clone(),
                                "deliveryStatus": "delivered",
                                "deliveredAt": "2026-01-01T00:00:00.000Z",
                                "deliveryMode": "steer",
                            })),
                        ),
                        other => response_failure(Some(&id), other, "unexpected command", None),
                    };
                    let mut line = serde_json::to_string(&response).unwrap();
                    line.push('\n');
                    if writer.write_all(line.as_bytes()).await.is_err() {
                        return;
                    }
                }
            });
        }
    });
    recorded
}

fn controller(
    socket: std::path::PathBuf,
    own_summary: Option<Value>,
) -> LinkAgentMessageController {
    LinkAgentMessageController {
        link: Arc::new(SupervisorLink::new(socket)),
        active_session_id: "aaa111".to_string(),
        worker_token: Some("tok-a".to_string()),
        own_summary: Arc::new(std::sync::Mutex::new(own_summary)),
        children: None,
    }
}

/// A scripted target worker socket for direct peer delivery: records every
/// command payload and answers `peer_auth` and `worker_deliver_message`.
async fn spawn_fake_worker(
    worker_socket: &std::path::Path,
) -> Arc<std::sync::Mutex<Vec<(String, Value)>>> {
    let listener = bind_transport(worker_socket, eukhe_bend::rules::fsmode::peer_verdict)
        .await
        .unwrap();
    let received = Arc::new(std::sync::Mutex::new(Vec::<(String, Value)>::new()));
    let recorded = Arc::clone(&received);
    tokio::spawn(async move {
        let stream = listener.accept().await.unwrap();
        let (reader, mut writer) = stream.split();
        let mut reader = crate::framing::PrivateFrameReader::new(
            reader,
            crate::framing::DEFAULT_PRIVATE_FRAME_LIMITS,
        );
        let hello = crate::framing::encode_private_frame(
            &json!({ "kind": "outbound", "outboundType": "daemon_hello" }),
            b"{}".as_slice(),
            crate::framing::DEFAULT_PRIVATE_FRAME_LIMITS,
        )
        .unwrap();
        writer.write_all(&hello).await.unwrap();
        loop {
            let Some(frame) = reader.read_frame().await.unwrap() else {
                return;
            };
            let command_type = frame
                .header
                .get("commandType")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            let request_id = frame
                .header
                .get("requestId")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            let payload: Value = serde_json::from_slice(&frame.payload).unwrap();
            recorded
                .lock()
                .unwrap()
                .push((command_type.clone(), payload.clone()));
            let response = match command_type.as_str() {
                "peer_auth" => response_success(
                    Some(&request_id),
                    "peer_auth",
                    Some(json!({
                        "workerInstanceId": "inst-b",
                        "activeSessionId": "bbb222",
                        "purpose": "worker",
                    })),
                ),
                "worker_deliver_message" => response_success(
                    Some(&request_id),
                    "worker_deliver_message",
                    Some(json!({
                        "id": "agentmsg_peer",
                        "source": "agent_message",
                        "target": {
                            "activeSessionId": "bbb222",
                            "sessionId": "sess-b",
                            "sessionName": "beta",
                            "runtimeKind": "top-level",
                        },
                        "message": payload["message"].clone(),
                        "deliveryStatus": "queued",
                        "queuedAt": "2026-01-01T00:00:00.000Z",
                        "deliveryMode": "steer",
                    })),
                ),
                other => response_failure(Some(&request_id), other, "unexpected", None),
            };
            let frame = crate::framing::encode_private_frame(
                &json!({
                    "kind": "outbound",
                    "requestId": request_id,
                    "outboundType": "response",
                }),
                &serde_json::to_vec(&response).unwrap(),
                crate::framing::DEFAULT_PRIVATE_FRAME_LIMITS,
            )
            .unwrap();
            writer.write_all(&frame).await.unwrap();
        }
    });
    received
}

/// A controller whose children host reads one durable child (`sub-kid1`,
/// live id `ddd444`) from its durable children roster: the same document
/// `rlm.list_subagents` reads.
fn controller_with_children(
    socket: std::path::PathBuf,
    own_summary: Option<Value>,
) -> LinkAgentMessageController {
    let children = crate::rlm_children::SupervisorChildSessions::new(
        Arc::new(SupervisorLink::new(socket.clone())),
        std::path::PathBuf::from("/agent"),
        "aaa111".to_string(),
    );
    let mut controller = controller(socket, own_summary);
    controller.children = Some(Arc::new(children));
    controller
}

/// Seed the durable children roster with one admitted child (the state
/// `rlm.spawn` leaves behind, without the supervisor round trip).
fn admit_child(controller: &LinkAgentMessageController, child: RlmChildIdentity) {
    controller
        .children
        .as_ref()
        .expect("children host")
        .set_durable_children_source(Arc::new(move || {
            let child = child.clone();
            Box::pin(async move { Ok(vec![child]) })
        }));
}

fn own_summary() -> Option<Value> {
    Some(json!({
        "activeSessionId": "aaa111",
        "sessionId": "sess-a",
        "sessionName": "alpha",
        "runtimeKind": "top-level",
    }))
}

/// The observe roster reduced to what the family classifiers decide:
/// each listed row's live id and relationship, in roster order.
fn labeled(
    sessions: &[Value],
    identity: &FamilyIdentity,
) -> Vec<(Option<String>, Option<AgentFamilyRelationship>)> {
    summaries_from_roster(sessions, identity, &[])
        .into_iter()
        .map(|summary| (summary.active_session_id, summary.relationship))
        .collect()
}

fn input() -> AgentMessageSendInput {
    AgentMessageSendInput::family(
        "bbb222".to_string(),
        "hello there".to_string(),
        Some(AgentFamilyRelationship::Child),
    )
}

/// Rows without a parent edge to or from this session never enter its
/// family: other root sessions are not reachable.
#[tokio::test]
async fn family_leaves_other_roots_out() {
    let dir = tempfile::TempDir::new().unwrap();
    let socket = dir.path().join("sup.sock");
    spawn_fake_supervisor(
        socket.clone(),
        json!({ "sessions": [
            { "activeSessionId": "aaa111", "sessionId": "sess-a", "sessionName": "alpha" },
            { "activeSessionId": "bbb222", "sessionId": "sess-b", "sessionName": "beta" },
            { "activeSessionId": "ccc333", "sessionId": "sess-c" },
        ]}),
        None,
    )
    .await;
    let controller = controller(socket, None);
    assert_eq!(controller.family().await.unwrap(), Vec::new());
}

/// The family view labels this session's registry children as Child
/// members (with the RLM child id and persisted session id as alias
/// selectors) and its own parent as the Parent member. A sibling (a row
/// sharing this session's parent) and a top-level row from another
/// family are not members, even with a matching name.
#[tokio::test]
async fn family_labels_children_and_parent_from_the_registry() {
    let dir = tempfile::TempDir::new().unwrap();
    let socket = dir.path().join("sup.sock");
    spawn_fake_supervisor(
        socket.clone(),
        json!({ "sessions": [
            { "activeSessionId": "aaa111", "sessionId": "sess-a", "sessionName": "alpha" },
            { "activeSessionId": "bbb222", "sessionId": "sess-b", "sessionName": "beta",
              "parentActiveSessionId": "ppp000", "parentSessionId": "sess-p",
              "runtimeKind": "subagent" },
            { "activeSessionId": "ddd444", "sessionId": "sess-d", "sessionName": "worker-a" },
            { "activeSessionId": "ppp000", "sessionId": "sess-p", "sessionName": "papa" },
            { "activeSessionId": "xxx999", "sessionId": "sess-x", "sessionName": "beta",
              "runtimeKind": "top-level" },
        ]}),
        None,
    )
    .await;
    let own_summary = Some(json!({
        "activeSessionId": "aaa111",
        "sessionId": "sess-a",
        "sessionName": "alpha",
        "parentActiveSessionId": "ppp000",
        "parentSessionId": "sess-p",
    }));
    let controller = controller_with_children(socket, own_summary);
    admit_child(
        &controller,
        RlmChildIdentity {
            rlm_child_id: "sub-kid1".to_string(),
            active_session_id: "ddd444".to_string(),
            session_id: Some("sess-d".to_string()),
            session_name: "worker-a".to_string(),
        },
    );
    let family = controller.family().await.unwrap();
    // TS `selectAgentFamily` order: parent, then children. Neither the
    // sibling (bbb222) nor the unrelated top-level row (xxx999) enters.
    assert_eq!(
        family,
        vec![
            AgentFamilyMember {
                relationship: AgentFamilyRelationship::Parent,
                id: "ppp000".to_string(),
                name: Some("papa".to_string()),
                aliases: vec!["sess-p".to_string()],
                path: None,
            },
            AgentFamilyMember {
                relationship: AgentFamilyRelationship::Child,
                id: "ddd444".to_string(),
                name: Some("worker-a".to_string()),
                aliases: vec!["sub-kid1".to_string(), "sess-d".to_string()],
                path: Some("alpha/worker-a".to_string()),
            },
        ]
    );
}

/// A child resolves its parent by the persisted session id too (the
/// live id can change across a parent worker restart).
#[tokio::test]
async fn family_resolves_the_parent_by_session_id() {
    let dir = tempfile::TempDir::new().unwrap();
    let socket = dir.path().join("sup.sock");
    spawn_fake_supervisor(
        socket.clone(),
        json!({ "sessions": [
            { "activeSessionId": "aaa111", "sessionId": "sess-a" },
            { "activeSessionId": "rrr777", "sessionId": "sess-p", "sessionName": "papa" },
        ]}),
        None,
    )
    .await;
    let own_summary = Some(json!({
        "activeSessionId": "aaa111",
        "sessionId": "sess-a",
        "parentActiveSessionId": "stale-parent",
        "parentSessionId": "sess-p",
    }));
    let controller = controller(socket, own_summary);
    let family = controller.family().await.unwrap();
    assert_eq!(family.len(), 1, "{family:?}");
    assert_eq!(family[0].relationship, AgentFamilyRelationship::Parent);
    assert_eq!(family[0].id, "rrr777");
}

/// Registry children the roster does not list stay addressable as Child
/// members keyed by their durable session id (the wake-resolvable
/// selector), the spawn-time live id kept as an alias.
#[tokio::test]
async fn family_keeps_off_roster_children_addressable() {
    let dir = tempfile::TempDir::new().unwrap();
    let socket = dir.path().join("sup.sock");
    spawn_fake_supervisor(
        socket.clone(),
        json!({ "sessions": [
            { "activeSessionId": "aaa111", "sessionId": "sess-a" },
        ]}),
        None,
    )
    .await;
    let controller = controller_with_children(socket, None);
    admit_child(
        &controller,
        RlmChildIdentity {
            rlm_child_id: "sub-kid2".to_string(),
            active_session_id: "eee555".to_string(),
            session_id: Some("sess-e".to_string()),
            session_name: "worker-b".to_string(),
        },
    );
    let family = controller.family().await.unwrap();
    assert_eq!(family.len(), 1, "{family:?}");
    assert_eq!(family[0].relationship, AgentFamilyRelationship::Child);
    assert_eq!(family[0].id, "sess-e");
    assert_eq!(family[0].name.as_deref(), Some("worker-b"));
    assert_eq!(family[0].aliases, vec!["sub-kid2", "eee555"]);
    assert_eq!(family[0].path, None, "an unnamed caller gives no path");
}

/// A refused ticket falls back to the supervisor-routed `send_message`.
#[tokio::test]
async fn refused_ticket_falls_back_to_the_supervisor_route() {
    let dir = tempfile::TempDir::new().unwrap();
    let socket = dir.path().join("sup.sock");
    spawn_fake_supervisor(socket.clone(), json!({ "sessions": [] }), None).await;
    let controller = controller(socket, own_summary());
    let receipt = controller.send_agent_message(input()).await.unwrap();
    assert_eq!(receipt.id, "agentmsg_direct");
    assert_eq!(receipt.target, "bbb222");
    assert_eq!(receipt.target_session_id.as_deref(), Some("sess-b"));
    assert_eq!(
        receipt.delivery_status,
        AgentMessageDeliveryStatus::Delivered
    );
    assert_eq!(receipt.message, "hello there");
    assert_eq!(receipt.receiver_role, Some(AgentFamilyRelationship::Child));
}

/// The self-target guard answers with the TS string before any wire
/// traffic.
#[tokio::test]
async fn self_target_is_refused() {
    let controller = controller(std::path::PathBuf::from("/nonexistent.sock"), None);
    let error = controller
        .send_agent_message(AgentMessageSendInput::family(
            "aaa111".to_string(),
            "note to self".to_string(),
            None,
        ))
        .await
        .unwrap_err();
    assert_eq!(
        error.to_string(),
        "Agent messaging cannot target the sending session"
    );
}

/// A minted ticket delivers straight to the target worker's socket,
/// addressed to the ticket's resolved session: `peer_auth` with the
/// worker purpose, then `worker_deliver_message` carrying the TS
/// sender identity block, and the receipt maps onto the kernel shape.
#[tokio::test]
async fn direct_ticket_delivers_to_the_target_worker_socket() {
    let dir = tempfile::TempDir::new().unwrap();
    let worker_socket = dir.path().join("worker.sock");
    let received = spawn_fake_worker(&worker_socket).await;

    let ticket = json!({
        "purpose": "worker",
        "socketPath": worker_socket.to_string_lossy(),
        "socketIdentity": { "dev": 1, "ino": 1 },
        "workerInstanceId": "inst-b",
        "activeSessionId": "bbb222",
        "grantId": "g1",
        "token": "secret",
        "expiresAt": "2026-01-01T00:00:30.000Z",
    });
    let socket = dir.path().join("sup.sock");
    spawn_fake_supervisor(socket.clone(), json!({ "sessions": [] }), Some(ticket)).await;
    let controller = controller(socket, own_summary());
    // The supervisor resolved the durable selector "sess-b" into the ticket.
    let receipt = controller
        .send_agent_message(AgentMessageSendInput {
            target: "sess-b".to_string(),
            ..input()
        })
        .await
        .unwrap();
    assert_eq!(receipt.id, "agentmsg_peer");
    assert_eq!(receipt.delivery_status, AgentMessageDeliveryStatus::Queued);
    assert_eq!(receipt.target, "bbb222");
    assert_eq!(receipt.target_session_name.as_deref(), Some("beta"));

    // The wire saw the exact two commands with the TS shapes.
    let received = received.lock().unwrap().clone();
    assert_eq!(received.len(), 2, "{received:?}");
    assert_eq!(received[0].0, "peer_auth");
    assert_eq!(received[0].1["purpose"], "worker");
    assert_eq!(received[0].1["grantId"], "g1");
    assert_eq!(received[1].0, "worker_deliver_message");
    let delivery = &received[1].1;
    assert_eq!(delivery["targetActiveSessionId"], "bbb222");
    assert_eq!(delivery["message"], "hello there");
    // TS sender identity block: endpoint fields plus the agent client id.
    assert_eq!(delivery["sender"]["activeSessionId"], "aaa111");
    assert_eq!(delivery["sender"]["sessionId"], "sess-a");
    assert_eq!(delivery["sender"]["sessionName"], "alpha");
    assert_eq!(delivery["sender"]["runtimeKind"], "top-level");
    assert_eq!(delivery["sender"]["clientId"], "agent");
    assert!(delivery.get("audience").is_none());
}

/// A peer direct delivery marks the ticket request and the delivered
/// payload with `audience: "peer"`.
#[tokio::test]
async fn peer_direct_ticket_marks_audience_on_request_and_delivery() {
    let dir = tempfile::TempDir::new().unwrap();
    let worker_socket = dir.path().join("worker.sock");
    let received = spawn_fake_worker(&worker_socket).await;
    let ticket = json!({
        "purpose": "worker",
        "socketPath": worker_socket.to_string_lossy(),
        "socketIdentity": { "dev": 1, "ino": 1 },
        "workerInstanceId": "inst-b",
        "activeSessionId": "bbb222",
        "grantId": "g1",
        "token": "secret",
        "expiresAt": "2026-01-01T00:00:30.000Z",
    });
    let socket = dir.path().join("sup.sock");
    let commands =
        spawn_fake_supervisor(socket.clone(), json!({ "sessions": [] }), Some(ticket)).await;
    let controller = controller(socket, own_summary());
    let receipt = controller
        .send_agent_message(AgentMessageSendInput::peer(
            "bbb222".to_string(),
            "hello peer".to_string(),
        ))
        .await
        .unwrap();
    assert_eq!(receipt.id, "agentmsg_peer");
    assert_eq!(receipt.message, "hello peer");

    let commands = commands.lock().unwrap().clone();
    let ticket_request = commands
        .iter()
        .find(|envelope| envelope["command"]["type"] == "get_worker_peer_transport")
        .expect("ticket request recorded");
    assert_eq!(ticket_request["command"]["audience"], "peer");

    let received = received.lock().unwrap().clone();
    assert_eq!(received.len(), 2, "{received:?}");
    let delivery = &received[1].1;
    assert_eq!(delivery["audience"], "peer");
    assert_eq!(delivery["message"], "hello peer");
}

/// A peer supervisor fallback carries `audience: "peer"` and the sending
/// worker's token; the family fallback carries neither.
#[tokio::test]
async fn peer_fallback_carries_audience_and_worker_token() {
    let dir = tempfile::TempDir::new().unwrap();
    let socket = dir.path().join("sup.sock");
    let commands = spawn_fake_supervisor(socket.clone(), json!({ "sessions": [] }), None).await;
    let controller = controller(socket, own_summary());
    let receipt = controller
        .send_agent_message(AgentMessageSendInput::peer(
            "bbb222".to_string(),
            "hello peer".to_string(),
        ))
        .await
        .unwrap();
    assert_eq!(receipt.id, "agentmsg_direct");
    assert_eq!(receipt.message, "hello peer");
    let commands = commands.lock().unwrap().clone();
    let send = commands
        .iter()
        .find(|envelope| envelope["command"]["type"] == "send_message")
        .expect("send_message recorded");
    assert_eq!(send["command"]["audience"], "peer");
    assert_eq!(send["command"]["workerToken"], "tok-a");
}

/// A session file recorded under a migrated storage root still names
/// its session: the durable id (the file-name stem) resolves the
/// alias when the canonical paths differ (the storage-root
/// re-parenting fix).
#[test]
fn same_session_file_resolves_the_storage_root_alias() {
    assert!(same_session_file(
        "/agent/sessions/01a0d0a5-e954-71b7-8479-8dc7980768a1.jsonl",
        "/agent/sessions/01a0d0a5-e954-71b7-8479-8dc7980768a1.jsonl",
    ));
    assert!(same_session_file(
        "/old-agent-root/sessions/01a0d0a5-e954-71b7-8479-8dc7980768a1.jsonl",
        "/agent/session-artifacts/sess-p/sub-1/01a0d0a5-e954-71b7-8479-8dc7980768a1.jsonl",
    ));
    assert!(!same_session_file(
        "/agent/sessions/01a0d0a5-e954-71b7-8479-8dc7980768a1.jsonl",
        "/agent/sessions/21b1e1b6-f065-4288-9fa0-9ec8980768a2.jsonl",
    ));
    // The durable id is uuid-shaped: a shared NON-uuid stem (arbitrary
    // create-provided sessionPath values) never aliases across families.
    assert!(!same_session_file(
        "/project-a/session.jsonl",
        "/project-b/session.jsonl",
    ));
}

/// The observe roster is the caller's parent and children with
/// edge-derived labels plus its own row (`isCurrent`): a sibling, the
/// subagents spawned by OTHER parents (the daemon-wide "every subagent is
/// a child" mislabel regression), and other roots never appear.
#[test]
fn summaries_label_the_nuclear_family_by_durable_edges() {
    let identity = FamilyIdentity {
        active_session_id: "kid111".to_string(),
        session_id: Some("sess-kid".to_string()),
        session_file: Some("/agent/session-artifacts/sess-p/sub-2/sess-kid.jsonl".to_string()),
        parent_active_session_id: Some("ppp000".to_string()),
        parent_session_id: Some("sess-p".to_string()),
        parent_session_path: Some("/agent/sessions/sess-p.jsonl".to_string()),
        rlm_depth: 1,
        session_name: None,
    };
    let sessions = vec![
        json!({
            "activeSessionId": "kid111", "sessionId": "sess-kid",
            "sessionName": "self", "runtimeKind": "subagent", "activity": "idle",
        }),
        json!({
            "activeSessionId": "ppp000", "sessionId": "sess-p",
            "sessionName": "papa", "runtimeKind": "top-level", "activity": "idle",
        }),
        json!({
            "activeSessionId": "sib222", "sessionId": "sess-sib",
            "sessionName": "sibling", "runtimeKind": "subagent", "activity": "working",
            "parentActiveSessionId": "ppp000", "parentSessionId": "sess-p",
        }),
        json!({
            "activeSessionId": "own333", "sessionId": "sess-own",
            "sessionName": "own-child", "runtimeKind": "subagent", "activity": "idle",
            "parentActiveSessionId": "kid111", "parentSessionId": "sess-kid",
        }),
        json!({
            "activeSessionId": "foreign444", "sessionId": "sess-foreign",
            "sessionName": "survey-stream-route", "runtimeKind": "subagent",
            "parentActiveSessionId": "other999", "parentSessionId": "sess-other",
        }),
        json!({
            "activeSessionId": "root555", "sessionId": "sess-root",
            "sessionName": "another-root", "runtimeKind": "top-level",
        }),
    ];
    let summaries = summaries_from_roster(&sessions, &identity, &[]);
    assert_eq!(summaries.len(), 3, "{summaries:?}");
    let current = summaries.iter().find(|s| s.is_current).unwrap();
    assert_eq!(current.active_session_id.as_deref(), Some("kid111"));
    assert_eq!(current.relationship, None);
    let parent = summaries
        .iter()
        .find(|s| s.active_session_id.as_deref() == Some("ppp000"))
        .unwrap();
    assert_eq!(parent.relationship, Some(AgentFamilyRelationship::Parent));
    // The sibling, the other family's subagent and the other root
    // session are outside the caller's reach: absent, never mislabeled.
    assert!(!summaries
        .iter()
        .any(|s| s.active_session_id.as_deref() == Some("sib222")));
    let child = summaries
        .iter()
        .find(|s| s.active_session_id.as_deref() == Some("own333"))
        .unwrap();
    assert_eq!(child.relationship, Some(AgentFamilyRelationship::Child));
    assert!(!summaries
        .iter()
        .any(|s| s.active_session_id.as_deref() == Some("foreign444")));
    assert!(!summaries
        .iter()
        .any(|s| s.active_session_id.as_deref() == Some("root555")));
}

/// A file binding one level down is a Child (a session a user created
/// under a parent, no spawn ids, exactly like a spawned one); a
/// same-depth binding — a fork of a non-root session — is not the
/// source's child, and the child never sees its siblings (TS
/// `selectAgentFamily`, reduced to parent and children).
#[test]
fn summaries_bind_a_child_one_level_down_and_leave_a_same_depth_fork_out() {
    let parent = FamilyIdentity {
        active_session_id: "ppp000".to_string(),
        session_id: Some("sess-p".to_string()),
        session_file: Some("/agent/sessions/sess-p.jsonl".to_string()),
        parent_session_path: Some("/agent/sessions/sess-r.jsonl".to_string()),
        rlm_depth: 1,
        ..Default::default()
    };
    let sessions = vec![
        json!({
            "activeSessionId": "ppp000", "sessionId": "sess-p",
            "runtimeKind": "top-level", "activity": "idle",
            "parentSessionPath": "/agent/sessions/sess-r.jsonl", "rlmDepth": 1,
        }),
        json!({
            "activeSessionId": "usr111", "sessionId": "sess-usr",
            "runtimeKind": "top-level", "activity": "working",
            "parentSessionPath": "/agent/sessions/sess-p.jsonl", "rlmDepth": 2,
        }),
        json!({
            "activeSessionId": "frk222", "sessionId": "sess-frk",
            "runtimeKind": "top-level", "activity": "working",
            "parentSessionPath": "/agent/sessions/sess-p.jsonl", "rlmDepth": 1,
        }),
    ];
    assert_eq!(
        labeled(&sessions, &parent),
        vec![
            (Some("ppp000".to_string()), None),
            (
                Some("usr111".to_string()),
                Some(AgentFamilyRelationship::Child)
            ),
        ]
    );

    // From the user child's own view: a binding-only subagent of the
    // same parent at the same depth is a sibling, outside its reach;
    // the fork — the same parent file one level up — is outside too.
    let user_child = FamilyIdentity {
        active_session_id: "usr111".to_string(),
        session_id: Some("sess-usr".to_string()),
        session_file: Some("/agent/sessions/sess-usr.jsonl".to_string()),
        parent_session_path: Some("/agent/sessions/sess-p.jsonl".to_string()),
        rlm_depth: 2,
        ..Default::default()
    };
    let sessions = vec![
        json!({
            "activeSessionId": "usr111", "sessionId": "sess-usr",
            "runtimeKind": "top-level", "activity": "working",
            "parentSessionPath": "/agent/sessions/sess-p.jsonl", "rlmDepth": 2,
        }),
        json!({
            "activeSessionId": "sub333", "sessionId": "sess-sub",
            "runtimeKind": "subagent", "activity": "idle",
            "parentSessionPath": "/agent/sessions/sess-p.jsonl", "rlmDepth": 2,
        }),
        json!({
            "activeSessionId": "frk222", "sessionId": "sess-frk",
            "runtimeKind": "top-level", "activity": "working",
            "parentSessionPath": "/agent/sessions/sess-p.jsonl", "rlmDepth": 1,
        }),
    ];
    assert_eq!(
        labeled(&sessions, &user_child),
        vec![(Some("usr111".to_string()), None)]
    );
}

/// A depth-0 binding is no parent edge (TS `familyCatalogEntry`): a
/// root fork names its source at depth 0 yet stays a root — never its
/// source's Child, and from its own view (built through `from_summary`,
/// the production path) never a child of its source. A root's
/// user-created child is still its Child.
#[test]
fn summaries_treat_a_root_fork_as_a_root() {
    let parent = FamilyIdentity {
        active_session_id: "ppp000".to_string(),
        session_id: Some("sess-p".to_string()),
        session_file: Some("/agent/sessions/sess-p.jsonl".to_string()),
        ..Default::default()
    };
    let sessions = vec![
        json!({
            "activeSessionId": "ppp000", "sessionId": "sess-p",
            "sessionName": "papa", "runtimeKind": "top-level", "activity": "idle",
        }),
        json!({
            "activeSessionId": "usr111", "sessionId": "sess-usr",
            "sessionName": "user-child", "runtimeKind": "top-level",
            "activity": "working",
            "parentSessionPath": "/agent/sessions/sess-p.jsonl", "rlmDepth": 1,
        }),
        json!({
            "activeSessionId": "frk222", "sessionId": "sess-frk",
            "sessionName": "fork", "runtimeKind": "top-level",
            "activity": "working",
            "parentSessionPath": "/agent/sessions/sess-p.jsonl", "rlmDepth": 0,
        }),
    ];
    assert_eq!(
        labeled(&sessions, &parent),
        vec![
            (Some("ppp000".to_string()), None),
            (
                Some("usr111".to_string()),
                Some(AgentFamilyRelationship::Child)
            ),
        ]
    );

    // From the root fork's own view: its source and every other root
    // are outside its family, never a Parent.
    let fork = FamilyIdentity::from_summary(
        Some(&json!({
            "sessionId": "sess-frk",
            "sessionFile": "/agent/sessions/sess-frk.jsonl",
            "parentSessionPath": "/agent/sessions/sess-p.jsonl",
            "rlmDepth": 0,
        })),
        "frk222",
    );
    let sessions = vec![
        json!({
            "activeSessionId": "frk222", "sessionId": "sess-frk",
            "runtimeKind": "top-level", "activity": "idle",
            "parentSessionPath": "/agent/sessions/sess-p.jsonl", "rlmDepth": 0,
        }),
        json!({
            "activeSessionId": "ppp000", "sessionId": "sess-p",
            "sessionName": "papa", "runtimeKind": "top-level", "activity": "idle",
            "sessionFile": "/agent/sessions/sess-p.jsonl", "rlmDepth": 0,
        }),
        json!({
            "activeSessionId": "oth444", "sessionId": "sess-oth",
            "runtimeKind": "top-level", "activity": "idle", "rlmDepth": 0,
        }),
    ];
    assert_eq!(
        labeled(&sessions, &fork),
        vec![(Some("frk222".to_string()), None)]
    );
}

/// A caller's observe roster marks its own row.
/// TS #2493: observe rows carry the typed family status (the busy
/// verdict: `running` while work is in flight, `idle` for a
/// resident-but-quiet session) plus the separate live activity axis —
/// a quiet row is `idle`, never the pre-fix `inactive` the coarse
/// activity mapping produced.
#[test]
fn summaries_carry_the_typed_status_and_activity() {
    let identity = FamilyIdentity {
        active_session_id: "me000".to_string(),
        session_id: Some("sess-me".to_string()),
        session_file: Some("/agent/sessions/sess-me.jsonl".to_string()),
        parent_active_session_id: Some("ppp00".to_string()),
        parent_session_id: Some("sess-p".to_string()),
        parent_session_path: Some("/agent/sessions/sess-p.jsonl".to_string()),
        rlm_depth: 1,
        session_name: None,
    };
    let sessions = vec![
        // The current session streams a tool call: running, tool work.
        json!({
            "activeSessionId": "me000", "sessionId": "sess-me", "runtimeKind": "top-level",
            "activity": "working", "isStreaming": true, "isCompacting": false,
            "isSessionActive": true, "isRunningTools": true, "attachedClients": 1,
        }),
        // The parent sits quiet with a client attached: idle, a user.
        json!({
            "activeSessionId": "ppp00", "sessionId": "sess-p", "runtimeKind": "top-level",
            "activity": "idle", "isStreaming": false, "isCompacting": false,
            "isSessionActive": false, "isRunningTools": false, "attachedClients": 1,
        }),
        // A child mid-compaction: running, compacting.
        json!({
            "activeSessionId": "ch111", "sessionId": "sess-ch", "runtimeKind": "subagent",
            "activity": "working", "isStreaming": false, "isCompacting": true,
            "isSessionActive": true, "isRunningTools": false, "attachedClients": 0,
            "parentActiveSessionId": "me000", "parentSessionId": "sess-me",
        }),
        // A quiet child with no client: idle, idle.
        json!({
            "activeSessionId": "ch222", "sessionId": "sess-ch2", "runtimeKind": "subagent",
            "activity": "idle", "isStreaming": false, "isCompacting": false,
            "isSessionActive": false, "isRunningTools": false, "attachedClients": 0,
            "parentActiveSessionId": "me000", "parentSessionId": "sess-me",
        }),
        // A passivated ledger child (the stop strips the live
        // `activeSessionId` and keys the durable session under `id`):
        // an INACTIVE family member, never a live quiet session, and
        // no activity axis (TS `resident: !!summary.activeSessionId`).
        json!({
            "id": "ch333", "sessionId": "sess-ch3", "runtimeKind": "subagent",
            "activity": "idle", "isStreaming": false, "isCompacting": false,
            "isSessionActive": false, "isRunningTools": false, "attachedClients": 0,
            "parentActiveSessionId": "me000", "parentSessionId": "sess-me",
        }),
    ];
    let summaries = summaries_from_roster(&sessions, &identity, &[]);
    assert_eq!(summaries.len(), 5, "{summaries:?}");
    let row = |id: &str| {
        summaries
            .iter()
            .find(|s| s.active_session_id.as_deref() == Some(id))
            .unwrap_or_else(|| panic!("missing row {id}: {summaries:?}"))
    };
    assert_eq!(row("me000").status, AgentFamilyStatus::Running);
    assert_eq!(row("me000").activity, Some(AgentObserveActivity::Tool));
    assert_eq!(row("ppp00").status, AgentFamilyStatus::Idle);
    assert_eq!(row("ppp00").activity, Some(AgentObserveActivity::User));
    assert_eq!(row("ch111").status, AgentFamilyStatus::Running);
    assert_eq!(
        row("ch111").activity,
        Some(AgentObserveActivity::Compacting)
    );
    assert_eq!(row("ch222").status, AgentFamilyStatus::Idle);
    assert_eq!(row("ch222").activity, Some(AgentObserveActivity::Idle));
    // The passivated child: inactive, with no activity axis at all
    // (TS marks the field absent for members with no live session).
    let passivated = summaries
        .iter()
        .find(|s| s.session_id == "sess-ch3")
        .expect("the passivated child stays an addressable family row");
    assert_eq!(passivated.status, AgentFamilyStatus::Inactive);
    assert_eq!(passivated.activity, None);
}

/// A root caller's observe roster lists neither the other root sessions
/// nor another family's subagents.
#[test]
fn summaries_leave_other_roots_and_foreign_children_out() {
    let identity = FamilyIdentity {
        active_session_id: "root111".to_string(),
        session_id: Some("sess-root".to_string()),
        session_file: Some("/agent/sessions/sess-root.jsonl".to_string()),
        ..Default::default()
    };
    let sessions = vec![
        json!({
            "activeSessionId": "root111", "sessionId": "sess-root",
            "runtimeKind": "top-level", "activity": "idle",
        }),
        json!({
            "activeSessionId": "root222", "sessionId": "sess-root2",
            "runtimeKind": "top-level", "activity": "idle",
        }),
        json!({
            "activeSessionId": "child999", "sessionId": "sess-child",
            "runtimeKind": "subagent", "parentActiveSessionId": "root222",
        }),
    ];
    assert_eq!(
        labeled(&sessions, &identity),
        vec![(Some("root111".to_string()), None)]
    );
}

/// The peers roster (`list_agent_peers` -> `agent_peer_summary`) carries
/// the session file under `sessionPath`, not `sessionFile`: a
/// passivated parent resolves by the alias on the peers shape too.
#[tokio::test]
async fn family_resolves_a_moved_parent_by_the_peers_roster_alias() {
    let dir = tempfile::TempDir::new().unwrap();
    let socket = dir.path().join("sup.sock");
    spawn_fake_supervisor(
        socket.clone(),
        json!({ "sessions": [
            { "activeSessionId": "aaa111", "sessionId": "sess-a" },
            { "activeSessionId": "rrr777", "sessionId": "sess-p", "sessionName": "papa",
              "sessionPath": "/agent/session-artifacts/sess-g/sub-9/01a0d0a5-e954-71b7-8479-8dc7980768a1.jsonl" },
        ]}),
        None,
    )
    .await;
    let own_summary = Some(json!({
        "activeSessionId": "aaa111",
        "sessionId": "sess-a",
        "parentActiveSessionId": "stale-parent",
        "parentSessionPath": "/old-agent-root/sessions/01a0d0a5-e954-71b7-8479-8dc7980768a1.jsonl",
        "rlmDepth": 1,
    }));
    let controller = controller(socket, own_summary);
    let family = controller.family().await.unwrap();
    assert_eq!(family.len(), 1, "{family:?}");
    assert_eq!(family[0].relationship, AgentFamilyRelationship::Parent);
    assert_eq!(family[0].id, "rrr777");
}

/// A child worker replacement (a new live id, the same rlm child id and
/// persisted session id) joins its registry record by the durable ids:
/// the family lists the child ONCE, never the roster row plus the
/// leftover registry entry.
#[tokio::test]
async fn family_joins_a_replaced_child_by_its_durable_ids() {
    let dir = tempfile::TempDir::new().unwrap();
    let socket = dir.path().join("sup.sock");
    spawn_fake_supervisor(
        socket.clone(),
        json!({ "sessions": [
            { "activeSessionId": "aaa111", "sessionId": "sess-a" },
            { "activeSessionId": "new999", "sessionId": "sess-kid",
              "sessionName": "kid", "rlmChildId": "sub-kid1",
              "parentActiveSessionId": "aaa111", "parentSessionId": "sess-a" },
        ]}),
        None,
    )
    .await;
    let controller = controller_with_children(socket, own_summary());
    admit_child(
        &controller,
        RlmChildIdentity {
            rlm_child_id: "sub-kid1".to_string(),
            active_session_id: "ddd444".to_string(),
            session_id: Some("sess-kid".to_string()),
            session_name: "kid".to_string(),
        },
    );
    let family = controller.family().await.unwrap();
    let children: Vec<_> = family
        .iter()
        .filter(|member| member.relationship == AgentFamilyRelationship::Child)
        .collect();
    assert_eq!(children.len(), 1, "{family:?}");
    assert_eq!(children[0].id, "new999");
    assert!(children[0].aliases.contains(&"sub-kid1".to_string()));
}

/// The family roster resolves a parent whose worker was replaced (the
/// live id went stale) through the durable persisted id, and a
/// parent whose recorded path moved (the storage-root migration)
/// through the session-file alias: the pre-restart child's
/// parent-reply reaches its true parent, never a name-holder.
#[tokio::test]
async fn family_resolves_a_moved_parent_by_the_session_file_alias() {
    let dir = tempfile::TempDir::new().unwrap();
    let socket = dir.path().join("sup.sock");
    spawn_fake_supervisor(
        socket.clone(),
        json!({ "sessions": [
            { "activeSessionId": "aaa111", "sessionId": "sess-a" },
            { "activeSessionId": "rrr777", "sessionId": "sess-p", "sessionName": "papa",
              "sessionFile": "/agent/session-artifacts/sess-g/sub-9/01a0d0a5-e954-71b7-8479-8dc7980768a1.jsonl" },
        ]}),
        None,
    )
    .await;
    let own_summary = Some(json!({
        "activeSessionId": "aaa111",
        "sessionId": "sess-a",
        "parentActiveSessionId": "stale-parent",
        "parentSessionPath": "/old-agent-root/sessions/01a0d0a5-e954-71b7-8479-8dc7980768a1.jsonl",
        "rlmDepth": 1,
    }));
    let controller = controller(socket, own_summary);
    let family = controller.family().await.unwrap();
    assert_eq!(family.len(), 1, "{family:?}");
    assert_eq!(family[0].relationship, AgentFamilyRelationship::Parent);
    assert_eq!(family[0].id, "rrr777");
}

/// Two branches under one root plus another root's family: the
/// supervisor roster (`list_agent_peers` with `scope: roster`, the peer
/// shape) the mesh tests read.
fn mesh_roster() -> Value {
    json!({ "sessions": [
        { "activeSessionId": "root00", "sessionId": "sess-root", "sessionName": "boss",
          "runtimeKind": "top-level", "status": "running" },
        { "activeSessionId": "aaa111", "sessionId": "sess-a", "sessionName": "kid-a",
          "runtimeKind": "subagent", "rlmDepth": 1, "status": "running",
          "parentActiveSessionId": "root00", "parentSessionId": "sess-root" },
        { "activeSessionId": "bbb222", "sessionId": "sess-b", "sessionName": "kid-b",
          "runtimeKind": "subagent", "rlmDepth": 1, "status": "idle",
          "parentActiveSessionId": "root00", "parentSessionId": "sess-root" },
        { "activeSessionId": "ccc333", "sessionId": "sess-c", "sessionName": "cousin",
          "runtimeKind": "subagent", "rlmDepth": 2, "status": "running", "rlmChildId": "sub-c",
          "note": "mapping the parser",
          "parentActiveSessionId": "bbb222", "parentSessionId": "sess-b" },
        { "activeSessionId": "zzz900", "sessionId": "sess-z", "sessionName": "other-boss",
          "runtimeKind": "top-level", "status": "running" },
        { "activeSessionId": "yyy800", "sessionId": "sess-y", "sessionName": "stranger",
          "runtimeKind": "subagent", "rlmDepth": 1, "status": "running",
          "parentActiveSessionId": "zzz900", "parentSessionId": "sess-z" },
    ]})
}

/// `kid-a`'s own summary: a subagent of `boss`.
fn kid_a_summary() -> Option<Value> {
    Some(json!({
        "activeSessionId": "aaa111",
        "sessionId": "sess-a",
        "sessionName": "kid-a",
        "runtimeKind": "subagent",
        "rlmDepth": 1,
        "parentActiveSessionId": "root00",
        "parentSessionId": "sess-root",
    }))
}

/// A subagent reaches only its parent: its sibling and a cousin on the
/// other branch are outside its family, by name or path alike.
#[tokio::test]
async fn a_subagent_reaches_only_its_parent_and_children() {
    let dir = tempfile::TempDir::new().unwrap();
    let socket = dir.path().join("sup.sock");
    spawn_fake_supervisor(socket.clone(), mesh_roster(), None).await;
    let controller = controller(socket, kid_a_summary());
    let family = controller.family().await.unwrap();
    assert_eq!(
        family,
        vec![AgentFamilyMember {
            relationship: AgentFamilyRelationship::Parent,
            id: "root00".to_string(),
            name: Some("boss".to_string()),
            aliases: vec!["sess-root".to_string()],
            path: None,
        }]
    );
    for selector in ["kid-b", "cousin", "kid-b/cousin", "stranger"] {
        let receiver =
            eukhe_core::agent_messaging::parse_receiver(&json!({ "receiver_name": selector }))
                .unwrap();
        let error =
            eukhe_core::agent_messaging::resolve_receiver(family.clone(), &receiver).unwrap_err();
        assert_eq!(
            error.to_string(),
            format!("No child of this agent matches \"{selector}\"; agents message only their parent and their own children")
        );
    }
}

/// The observe roster is the caller's parent and children: from `kid-b`,
/// the root, its own row and its child carrying the roster note; its
/// sibling and the other root's family stay out.
#[test]
fn summaries_reach_parent_and_children_with_their_notes() {
    let roster = mesh_roster();
    let sessions = roster["sessions"].as_array().unwrap().clone();
    let identity = FamilyIdentity::from_summary(Some(&sessions[2]), "bbb222");
    let summaries = summaries_from_roster(&sessions, &identity, &[]);
    assert_eq!(
        summaries
            .iter()
            .map(|summary| (
                summary.active_session_id.clone(),
                summary.relationship,
                summary.note.clone()
            ))
            .collect::<Vec<_>>(),
        vec![
            (
                Some("root00".to_string()),
                Some(AgentFamilyRelationship::Parent),
                None
            ),
            (Some("bbb222".to_string()), None, None),
            (
                Some("ccc333".to_string()),
                Some(AgentFamilyRelationship::Child),
                Some("mapping the parser".to_string())
            ),
        ]
    );
}

/// Peer discovery lists live peer rows, drops the caller's own row, drops
/// rows with no live active session id, and preserves the roster fields.
#[tokio::test]
async fn list_peers_maps_live_rows_and_excludes_self() {
    let dir = tempfile::TempDir::new().unwrap();
    let socket = dir.path().join("sup.sock");
    let roster = json!({
        "sessions": [
            {
                "activeSessionId": "aaa111",
                "sessionId": "sess-a",
                "sessionName": "alpha",
            },
            {
                "activeSessionId": "bbb222",
                "sessionId": "sess-b",
                "sessionName": "beta",
                "firstMessage": "map the parser",
                "cwd": "/repo",
                "runtimeKind": "subagent",
                "status": "running",
                "isStreaming": true,
                "unfinishedActionCount": 2,
                "model": "model-b",
                "thinkingLevel": "high",
                "modified": 1_700_000_000,
                "messageCount": 4,
            },
            {
                "id": "ccc333",
                "sessionId": "sess-c",
            },
        ]
    });
    let commands = spawn_fake_supervisor(socket.clone(), roster, None).await;
    let observer = LinkAgentObserveController::new(
        Arc::new(SupervisorLink::new(socket)),
        "aaa111".to_string(),
        Some("tok-a".to_string()),
        Arc::new(std::sync::Mutex::new(None)),
        None,
    );
    let peers = observer.list_peers().await.unwrap();
    assert_eq!(
        peers,
        vec![AgentPeerSummary {
            active_session_id: "bbb222".to_string(),
            session_id: "sess-b".to_string(),
            session_name: Some("beta".to_string()),
            first_message: Some("map the parser".to_string()),
            cwd: "/repo".to_string(),
            runtime_kind: "subagent".to_string(),
            status: AgentFamilyStatus::Running,
            is_streaming: true,
            unfinished_action_count: 2,
            model: Some("model-b".to_string()),
            thinking_level: Some("high".to_string()),
            modified: Some(1_700_000_000),
            message_count: Some(4),
        }]
    );
    let commands = commands.lock().unwrap().clone();
    let list = commands
        .iter()
        .find(|envelope| envelope["command"]["type"] == "list_agent_peers")
        .expect("list_agent_peers recorded");
    assert_eq!(list["command"]["workerToken"], "tok-a");
}

/// A headless observer has no authenticated worker identity and lists no
/// peers without contacting the supervisor.
#[tokio::test]
async fn list_peers_is_empty_for_headless_without_a_request() {
    let dir = tempfile::TempDir::new().unwrap();
    let socket = dir.path().join("sup.sock");
    let commands = spawn_fake_supervisor(socket.clone(), json!({ "sessions": [] }), None).await;
    let observer = LinkAgentObserveController::new(
        Arc::new(SupervisorLink::new(socket)),
        "headless-1".to_string(),
        None,
        Arc::new(std::sync::Mutex::new(None)),
        None,
    );
    assert_eq!(
        observer.list_peers().await.unwrap(),
        [] as [eukhe_core::agent_messaging::AgentPeerSummary; 0]
    );
    assert!(commands.lock().unwrap().is_empty());
}
