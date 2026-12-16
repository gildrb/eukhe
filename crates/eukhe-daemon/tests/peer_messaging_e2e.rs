//! Peer messaging e2e (thin-supervisor stage 3).
//!
//! Four verifiers over real spawned worker processes and real supervisor
//! processes. Family sends follow parent/child edges; an explicit peer send
//! targets another live session. The worker-to-worker pair is a root session B
//! and its RLM child A, spawned through a `SupervisorChildSessions`
//! registry bound to B (the spawn ledger records the edge the kin check reads):
//!
//! 1. A kernel `agent_message.send` in worker A to its parent passes the
//!    kin check, mints a single-use `worker` ticket, burns it on worker
//!    B's own socket, and delivers the message with the TS sender identity
//!    block; B runs the rendered prompt exactly once.
//! 2. An explicit peer send exercises the `peer` audience through the ticket
//!    and delivery path; the recipient renders the peer-labeled sender identity.
//! 3. The previously-hanging client-to-client shape (two attached clients,
//!    a message from A's kernel into session B) completes: the receipt is
//!    observed, the prompt renders once in B, and the supervisor's route
//!    plane never starves (both clients stay served afterwards).
//! 4. A supervisor `kill -9` mid-conversation does not stop messaging: the
//!    workers re-register with the restarted supervisor and the next kernel
//!    send still delivers.
//!
//! The sessions run the real agent engine over the scripted faux provider
//! (`engine: "faux"`), so the kernel host request, the supervisor link, the
//! kin check, the peer ticket, and the direct socket delivery are all
//! exercised for real.
//!
//! Exercises `AF_UNIX` sockets and process-group kills.
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use eukhe_core::durable::children::{
    RlmChildIdentity, RlmChildPromptRequest, RlmChildRunState, RlmChildSpawnRequest,
    RlmChildWaitRequest, RlmSubagentHost,
};
use eukhe_daemon::rlm_children::{ParentIdentity, SupervisorChildSessions};
use eukhe_daemon::supervisor_link::SupervisorLink;
use serde_json::{json, Value};

#[path = "support/supervisor.rs"]
mod supervisor;
use supervisor::process::Daemon;
use supervisor::spawn_listening as spawn_supervisor;

#[path = "support/command_client.rs"]
mod command_client;
type Client = command_client::Client<30, 30>;

/// One faux-engine session script written to disk.
fn write_faux_script(dir: &Path, name: &str, responses: &Value) -> PathBuf {
    let path = dir.join(format!("{name}.json"));
    std::fs::write(
        &path,
        json!({ "engine": "faux", "responses": responses }).to_string(),
    )
    .expect("write faux script");
    path
}

/// The kernel cell that calls one host request and records its receipt (or
/// the failure) on disk for the test to read. Every send cell shares this
/// recording contract, so a failure is never mistaken for a missing receipt.
fn host_request_cell(command: &str, payload: &Value, receipt_path: &Path) -> String {
    let payload = payload.to_string();
    format!(
        "from rlm import host_request\nimport json, traceback\ntry:\n    receipt = await host_request({command:?}, {payload})\n    open({receipt_path:?}, \"w\").write(json.dumps(receipt))\nexcept Exception:\n    open({error_path:?}, \"w\").write(traceback.format_exc())",
        receipt_path = receipt_path.display().to_string(),
        error_path = receipt_path.with_extension("error").display().to_string(),
    )
}

/// The kernel cell that sends one agent message to the sender's parent and
/// records the receipt (or the failure) on disk for the test to read. The
/// kernel's `rlm` name is the namespace object; `host_request` imports
/// from the runtime module.
fn send_cell(message: &str, receipt_path: &Path) -> String {
    host_request_cell(
        "agent_message.send",
        &json!({ "message": message, "receiver_role": "parent" }),
        receipt_path,
    )
}

fn python_tool_call(code: &str) -> Value {
    json!({ "content": [
        { "type": "toolCall", "name": "python", "arguments": { "code": code } },
    ] })
}

struct Session {
    active_session_id: String,
    session_id: String,
}

/// Create the named faux-engine root session through the supervisor; its
/// session file is the parent edge's key.
fn create_root_session(
    client: &mut Client,
    name: &str,
    script: &Path,
    dir: &Path,
    sessions_dir: &Path,
) -> (Session, String) {
    client.send_command(
        "create",
        &json!({
            "type": "create",
            "name": name,
            "config": {
                "cwd": dir.to_string_lossy(),
                "sessionDir": sessions_dir.to_string_lossy(),
                "script": script.to_string_lossy(),
            },
        }),
    );
    let response = client.read_response("create");
    assert_eq!(
        response["success"], true,
        "create {name} failed: {response}"
    );
    let data = &response["data"];
    let session = Session {
        active_session_id: data["activeSessionId"]
            .as_str()
            .or_else(|| data["id"].as_str())
            .expect("active session id")
            .to_string(),
        session_id: data["sessionId"].as_str().unwrap_or_default().to_string(),
    };
    let session_file = data["sessionFile"]
        .as_str()
        .expect("session file")
        .to_string();
    (session, session_file)
}

/// Spawn the named RLM child of `parent` through a child registry bound
/// to it (the construction the parent's worker performs), and wait until
/// the child's spawn turn answered.
async fn spawn_child(
    socket: &Path,
    agent_dir: &Path,
    dir: &Path,
    parent: &Session,
    parent_session_file: String,
    name: &str,
    script: &Path,
) -> Session {
    let children = SupervisorChildSessions::new(
        Arc::new(SupervisorLink::new(socket.to_path_buf())),
        agent_dir.to_path_buf(),
        parent.active_session_id.clone(),
    );
    children.set_identity(ParentIdentity {
        rlm_depth: 0,
        rlm_max_depth: 1,
        model: Some("faux/faux-1".to_string()),
        cwd: Some(dir.to_string_lossy().to_string()),
        session_id: Some(parent.session_id.clone()),
        session_file: Some(parent_session_file),
        thinking: None,
        child_script: Some(script.to_string_lossy().to_string()),
    });
    let rlm_child_id = "sub-00000001".to_string();
    let child = children
        .spawn(RlmChildSpawnRequest {
            idempotency_key: "rlm:1:spawn".to_string(),
            child: RlmChildIdentity {
                rlm_child_id: rlm_child_id.clone(),
                session_id: "01000000-0000-4000-8000-000000000001".to_string(),
            },
            name: name.to_string(),
            prompt: "start".to_string(),
            model: None,
            thinking: None,
            depth: 1,
            max_depth: 1,
            spawned_by_request_id: None,
            parent_task_id: "1".to_string(),
            workspace: eukhe_core::child_workspace::WorkspaceMode::Shared,
            worker: false,
            acceptance: None,
            tree: None,
        })
        .await
        .expect("spawn the child");
    children
        .prompt(RlmChildPromptRequest::task(
            "rlm:1:prompt".to_string(),
            child.session_id.clone(),
            rlm_child_id.clone(),
            "start".to_string(),
        ))
        .await
        .expect("prompt the child");
    let deadline = Instant::now() + Duration::from_mins(1);
    loop {
        let observation = children
            .wait_settled(RlmChildWaitRequest {
                session_id: child.session_id.clone(),
                rlm_child_id: rlm_child_id.clone(),
                timeout_ms: 2_000,
            })
            .await
            .expect("wait for the child");
        match observation.state {
            RlmChildRunState::Answered { .. } => break,
            RlmChildRunState::Failed { failure, error } => {
                panic!("child {name} spawn turn failed ({failure}): {error}")
            }
            RlmChildRunState::Running | RlmChildRunState::Idle { .. } => assert!(
                Instant::now() < deadline,
                "child {name} spawn turn never settled"
            ),
        }
    }
    Session {
        active_session_id: child.active_session_id,
        session_id: child.session_id,
    }
}

fn prompt(client: &mut Client, id: &str, active_session_id: &str, text: &str) {
    client.send_command(
        id,
        &json!({ "type": "prompt", "activeSessionId": active_session_id, "message": text }),
    );
    let response = client.read_response(id);
    assert_eq!(response["success"], true, "prompt failed: {response}");
}

fn wait_idle(client: &mut Client, id: &str, active_session_id: &str) {
    client.send_command(
        id,
        &json!({ "type": "wait_for_idle", "activeSessionId": active_session_id }),
    );
    let response = client.read_response(id);
    assert_eq!(
        response["success"], true,
        "wait_for_idle failed: {response}"
    );
}

/// The session's messages through the supervisor route.
fn messages(client: &mut Client, id: &str, active_session_id: &str) -> String {
    client.send_command(
        id,
        &json!({ "type": "get_messages", "activeSessionId": active_session_id }),
    );
    let response = client.read_response(id);
    assert_eq!(response["success"], true, "get_messages failed: {response}");
    serde_json::to_string(&response["data"]).expect("messages json")
}

/// A proof harness: supervisor, the faux root B and its faux child A, a
/// client.
struct Messaging {
    dir: tempfile::TempDir,
    daemon: Daemon,
    socket: PathBuf,
    receipts_dir: PathBuf,
    alpha: Session,
    beta: Session,
}

/// The receipt the kernel cell recorded for `index`, or the recorded
/// failure (which fails the test with the traceback).
fn read_receipt(messaging: &Messaging, index: usize) -> Value {
    let receipt_path = messaging.receipts_dir.join(format!("{index}.json"));
    let error_path = messaging.receipts_dir.join(format!("{index}.error"));
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if let Ok(error) = std::fs::read_to_string(&error_path) {
            panic!("agent_message.send failed in the kernel cell: {error}");
        }
        if let Ok(content) = std::fs::read_to_string(&receipt_path) {
            return serde_json::from_str(&content).expect("receipt json");
        }
        assert!(
            Instant::now() < deadline,
            "receipt {index} never appeared in {}",
            messaging.receipts_dir.display()
        );
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// The alpha script: the spawn turn's answer, then two full turns (a send
/// tool call plus the closing text each): the faux provider queues its
/// responses across the whole session, so the second post-restart turn
/// consumes the second pair. Each send records its receipt at
/// `receipts/0.json`.
fn alpha_responses(receipts_dir: &Path) -> Value {
    let receipt_path = receipts_dir.join("0.json");
    let send = python_tool_call(&send_cell("hello from alpha", &receipt_path));
    json!([
        { "text": "alpha spawned" },
        send,
        { "text": "alpha turn done" },
        send,
        { "text": "alpha turn done" },
    ])
}

/// The alpha script for a peer send to the live `target` session.
fn peer_responses(receipts_dir: &Path, target: &str) -> Value {
    let receipt_path = receipts_dir.join("0.json");
    let send = python_tool_call(&host_request_cell(
        "agent_message.send_peer",
        &json!({ "target": target, "message": "hello from peer" }),
        &receipt_path,
    ));
    json!([
        { "text": "alpha spawned" },
        send,
        { "text": "alpha peer turn done" },
    ])
}

/// Spawn the supervisor, the root session B, and its child A. The alpha
/// script is built after B exists because a peer send targets B's live
/// session id.
fn setup_messaging_with(
    alpha_responses: impl FnOnce(&Path, &Session) -> Value,
    beta_responses: &Value,
) -> Messaging {
    let dir = tempfile::TempDir::new().expect("temp dir");
    let socket = dir.path().join("daemon.sock");
    let agent_dir = dir.path().join("agent");
    let sessions_dir = agent_dir.join("sessions");
    std::fs::create_dir_all(&sessions_dir).expect("sessions dir");

    let receipts_dir = dir.path().join("receipts");
    std::fs::create_dir_all(&receipts_dir).expect("receipts dir");
    // One reply per delivered prompt (two turns arrive over the session).
    let beta_path = write_faux_script(dir.path(), "beta", beta_responses);

    let receipts = receipts_dir;
    let daemon = spawn_supervisor(&socket, &agent_dir);
    let (mut client, _hello) = Client::connect(&socket);
    let (beta, beta_session_file) =
        create_root_session(&mut client, "beta", &beta_path, dir.path(), &sessions_dir);
    let alpha_path = write_faux_script(dir.path(), "alpha", &alpha_responses(&receipts, &beta));
    let alpha = tokio::runtime::Runtime::new()
        .expect("tokio runtime")
        .block_on(spawn_child(
            &socket,
            &agent_dir,
            dir.path(),
            &beta,
            beta_session_file,
            "alpha",
            &alpha_path,
        ));
    Messaging {
        dir,
        daemon,
        socket,
        receipts_dir: receipts,
        alpha,
        beta,
    }
}

fn setup_messaging() -> Messaging {
    setup_messaging_with(
        |receipts, _| alpha_responses(receipts),
        &json!([ { "text": "beta reply" }, { "text": "beta reply" } ]),
    )
}

/// Verifier 1: a kernel send in child A to its parent delivers straight
/// through the peer transport into worker B, with the TS sender identity.
#[test]
fn worker_to_worker_kernel_send_delivers_over_the_peer_transport() {
    let messaging = setup_messaging();
    let Messaging {
        ref alpha,
        ref beta,
        ..
    } = &messaging;
    let (mut client, _hello) = Client::connect(&messaging.socket);

    prompt(
        &mut client,
        "p1",
        &alpha.active_session_id,
        "report to your parent",
    );
    wait_idle(&mut client, "w1", &alpha.active_session_id);
    // B runs the delivered prompt.
    wait_idle(&mut client, "w2", &beta.active_session_id);

    // The kernel cell observed the delivery receipt: the TS receipt shape
    // with the target endpoint and the delivery status.
    let receipt = read_receipt(&messaging, 0);
    assert_eq!(
        receipt["target"]["activeSessionId"], beta.active_session_id,
        "the receipt targets B: {receipt}"
    );
    assert_eq!(receipt["target"]["sessionId"], beta.session_id);
    assert_eq!(receipt["deliveryStatus"], "delivered", "{receipt}");
    assert_eq!(receipt["deliveryMode"], "steer");
    assert!(receipt["id"].as_str().unwrap().starts_with("agentmsg_"));
    let alpha_messages = messages(&mut client, "gm1", &alpha.active_session_id);
    assert!(
        alpha_messages.contains("alpha turn done"),
        "A's turn finished: {alpha_messages}"
    );

    // B rendered the agent-message prompt exactly once, from the TS sender
    // identity (the sending session's name, labeled as B's child).
    let beta_messages = messages(&mut client, "gm2", &beta.active_session_id);
    let prompt = "[agent-message from child:alpha]\\n\\nhello from alpha";
    assert_eq!(
        beta_messages.matches(prompt).count(),
        1,
        "B must render the delivered prompt once: {beta_messages}"
    );
    assert!(
        beta_messages.contains("beta reply"),
        "B answered the delivered prompt: {beta_messages}"
    );
    // The delivery renders as the agent_message custom row (TS
    // `createAgentSessionMessage`): the rendered prompt is the row content
    // and the raw body rides `details.message`, so the body shows up in
    // both. The delivered prompt is still the only extra prompt B ever
    // saw.
    assert_eq!(
        beta_messages.matches("hello from alpha").count(),
        2,
        "the body rides the card content and details.message: {beta_messages}"
    );
    let beta_rows: Value =
        serde_json::from_str(&beta_messages).expect("the messages payload parses");
    let delivered = beta_rows["messages"]
        .as_array()
        .expect("messages array")
        .iter()
        .find(|row| row.get("customType").and_then(Value::as_str) == Some("agent_message"))
        .expect("the delivered prompt renders as the agent_message custom row");
    assert_eq!(delivered["role"], "custom");
    assert_eq!(
        delivered["content"],
        "[agent-message from child:alpha]\n\nhello from alpha"
    );
    assert_eq!(delivered["display"], true);
    assert_eq!(delivered["details"]["message"], "hello from alpha");
    assert!(
        delivered["details"]["id"]
            .as_str()
            .is_some_and(|id| id.starts_with("agentmsg_")),
        "the card details carry the delivery id: {delivered}"
    );

    // A's closing turn completed too.
    assert!(
        alpha_messages.contains("alpha turn done"),
        "A's turn finished: {alpha_messages}"
    );
}

/// Verifier 1b: an explicit peer send carries the peer audience through the
/// ticket and delivery path, and the recipient renders the peer-labeled
/// sender identity.
#[test]
fn peer_audience_delivers_with_peer_label() {
    let messaging = setup_messaging_with(
        |receipts, beta| peer_responses(receipts, &beta.active_session_id),
        &json!([ { "text": "beta reply" } ]),
    );
    let Messaging {
        ref alpha,
        ref beta,
        ..
    } = &messaging;
    let (mut client, _hello) = Client::connect(&messaging.socket);

    prompt(
        &mut client,
        "p1",
        &alpha.active_session_id,
        "message a peer",
    );
    wait_idle(&mut client, "w1", &alpha.active_session_id);
    wait_idle(&mut client, "w2", &beta.active_session_id);

    let receipt = read_receipt(&messaging, 0);
    assert_eq!(
        receipt["target"]["activeSessionId"], beta.active_session_id,
        "the receipt targets B: {receipt}"
    );
    assert_eq!(receipt["deliveryStatus"], "delivered", "{receipt}");

    let beta_messages = messages(&mut client, "gm1", &beta.active_session_id);
    let prompt = "[agent-message from peer:alpha]\\n\\nhello from peer";
    assert_eq!(
        beta_messages.matches(prompt).count(),
        1,
        "B must render the peer-labeled prompt once: {beta_messages}"
    );
    assert!(
        beta_messages.contains("beta reply"),
        "B answered the delivered peer prompt: {beta_messages}"
    );
    let beta_rows: Value =
        serde_json::from_str(&beta_messages).expect("the messages payload parses");
    let delivered = beta_rows["messages"]
        .as_array()
        .expect("messages array")
        .iter()
        .find(|row| row.get("customType").and_then(Value::as_str) == Some("agent_message"))
        .expect("the delivered peer prompt renders as the agent_message custom row");
    assert_eq!(
        delivered["content"],
        "[agent-message from peer:alpha]\n\nhello from peer"
    );
    assert_eq!(delivered["details"]["message"], "hello from peer");
    assert_eq!(delivered["details"]["fromRelationship"], "peer");
}

/// Verifier 2: the previously-hanging client-to-client shape. Both clients
/// are attached; a kernel send from A into B completes with a receipt, B
/// renders the prompt once, and the supervisor's route plane stays healthy
/// (both clients keep getting answers afterwards).
#[test]
fn attached_client_to_client_send_completes_without_route_starvation() {
    let messaging = setup_messaging();
    let Messaging {
        ref alpha,
        ref beta,
        ref socket,
        ..
    } = messaging;

    // Two attached clients, one per session.
    let (mut client_a, _hello_a) = Client::connect(socket);
    client_a.send_command(
        "attach-a",
        &json!({ "type": "attach", "activeSessionId": alpha.active_session_id }),
    );
    let attached_a = client_a.read_response("attach-a");
    assert_eq!(attached_a["success"], true, "attach A failed: {attached_a}");
    let (mut client_b, _hello_b) = Client::connect(socket);
    client_b.send_command(
        "attach-b",
        &json!({ "type": "attach", "activeSessionId": beta.active_session_id }),
    );
    let attached_b = client_b.read_response("attach-b");
    assert_eq!(attached_b["success"], true, "attach B failed: {attached_b}");

    // The send turn: A's kernel messages B while both clients are attached.
    prompt(
        &mut client_a,
        "p1",
        &alpha.active_session_id,
        "message beta please",
    );
    wait_idle(&mut client_a, "w1", &alpha.active_session_id);

    // B's attached client sees the delivered prompt turn.
    let started = Instant::now();
    let beta_messages = loop {
        assert!(
            started.elapsed() < Duration::from_secs(15),
            "B never ran the delivered prompt"
        );
        let beta_messages = messages(&mut client_b, "gm2", &beta.active_session_id);
        if beta_messages.contains("beta reply") {
            break beta_messages;
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    assert_eq!(
        beta_messages
            .matches("[agent-message from child:alpha]")
            .count(),
        1,
        "prompt rendered once in B: {beta_messages}"
    );
    assert!(beta_messages.contains("beta reply"), "{beta_messages}");

    // The receipt was observed by A's kernel.
    let receipt = read_receipt(&messaging, 0);
    assert_eq!(
        receipt["target"]["activeSessionId"], beta.active_session_id,
        "receipt observed: {receipt}"
    );

    // No route starvation: both clients keep getting fresh answers, and
    // events still flow to the attached clients.
    let served_by = Instant::now();
    client_a.send_command(
        "state-a",
        &json!({ "type": "get_state", "activeSessionId": alpha.active_session_id }),
    );
    let state_a = client_a.read_response("state-a");
    assert_eq!(
        state_a["success"], true,
        "A's client stayed served: {state_a}"
    );
    client_b.send_command(
        "state-b",
        &json!({ "type": "get_state", "activeSessionId": beta.active_session_id }),
    );
    let state_b = client_b.read_response("state-b");
    assert_eq!(
        state_b["success"], true,
        "B's client stayed served: {state_b}"
    );
    assert!(
        served_by.elapsed() < Duration::from_secs(5),
        "the supervisor route plane answered promptly"
    );
}

/// Verifier 3: a supervisor death mid-conversation does not stop the
/// workers; after they re-register with the restarted supervisor, the next
/// kernel send still delivers over the peer transport.
#[test]
fn supervisor_death_mid_conversation_still_delivers_after_re_registration() {
    let mut messaging = setup_messaging();
    let alpha_id = messaging.alpha.active_session_id.clone();
    let beta_id = messaging.beta.active_session_id.clone();
    let agent_dir = messaging.dir.path().join("agent");

    let (mut client, _hello) = Client::connect(&messaging.socket);
    // Turn 1 completes before the supervisor dies.
    prompt(&mut client, "p1", &alpha_id, "first message");
    wait_idle(&mut client, "w1", &alpha_id);
    wait_idle(&mut client, "w2", &beta_id);
    let beta_messages = messages(&mut client, "gm1", &beta_id);
    assert_eq!(
        beta_messages
            .matches("[agent-message from child:alpha]")
            .count(),
        1
    );

    // kill -9 the supervisor; both workers keep running.
    messaging.daemon.child.kill().expect("kill -9 supervisor");
    let _ = messaging.daemon.child.wait();

    // Restart the supervisor on the same socket and agent dir.
    let daemon = spawn_supervisor(&messaging.socket, &agent_dir);
    messaging.daemon = daemon;
    let (mut client, _hello2) = Client::connect(&messaging.socket);

    // Both workers re-register within a bounded window (the roster and the
    // worker connections come back with them).
    let started = Instant::now();
    let re_registered = loop {
        assert!(
            started.elapsed() < Duration::from_secs(30),
            "workers did not re-register after the restart"
        );
        client.send_command("list", &json!({ "type": "list" }));
        let response = client.read_response("list");
        let sessions = response["data"]["sessions"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        if sessions.len() == 2
            && sessions.iter().all(|session| {
                session
                    .get("sessionId")
                    .and_then(Value::as_str)
                    .is_some_and(|id| !id.is_empty())
            })
        {
            break sessions;
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    assert_eq!(re_registered.len(), 2);

    // The next kernel send still delivers: the supervisor link reconnects,
    // the ticket mints against the rebuilt roster, and B runs the prompt.
    prompt(&mut client, "p2", &alpha_id, "second message");
    wait_idle(&mut client, "w3", &alpha_id);
    wait_idle(&mut client, "w4", &beta_id);

    // The post-restart send observed its own receipt (the script's second
    // turn rewrites the receipt file).
    let receipt = read_receipt(&messaging, 0);
    assert_eq!(
        receipt["target"]["activeSessionId"], beta_id,
        "post-restart receipt observed: {receipt}"
    );
    let beta_messages = messages(&mut client, "gm3", &beta_id);
    assert_eq!(
        beta_messages
            .matches("[agent-message from child:alpha]")
            .count(),
        2,
        "both delivered prompts rendered in B: {beta_messages}"
    );
    // Each delivery's card carries the body twice (content plus
    // details.message), so two sends render the body four times while the
    // bracketed prompt stays once per send.
    assert_eq!(
        beta_messages.matches("hello from alpha").count(),
        4,
        "the delivered message body rendered twice per send: {beta_messages}"
    );
}
