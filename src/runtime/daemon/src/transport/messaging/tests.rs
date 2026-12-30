use super::*;
use crate::supervisor::registry::ResidentWorker;
use crate::supervisor::SupervisorOptions;
use eukhe_types::daemon::{
  DaemonWorkerDescriptor, DaemonWorkerLifecycle, DurableDaemonCreateCommand,
};

/// The supervisor sender endpoint carries the source session's durable
/// parent edge, so the receiving worker can label the delivery by its
/// TRUE relationship (the peer transport's sender block matches).
#[test]
fn sender_endpoint_carries_the_durable_parent_edge() {
  let sender = sender_endpoint_from_summary(
    &json!({
        "activeSessionId": "ddd444",
        "sessionId": "sess-kid",
        "sessionName": "kid",
        "runtimeKind": "subagent",
        "parentActiveSessionId": "aaa111",
        "parentSessionId": "sess-a",
        "parentSessionPath": "/agent/sessions/sess-a.jsonl",
    }),
    "client-1",
  );
  assert_eq!(sender["parentActiveSessionId"], "aaa111");
  assert_eq!(sender["parentSessionId"], "sess-a");
  assert_eq!(sender["parentSessionPath"], "/agent/sessions/sess-a.jsonl");

  // A top-level source carries no parent edge: the endpoint omits the
  // fields entirely.
  let root = sender_endpoint_from_summary(
    &json!({
        "activeSessionId": "aaa111",
        "sessionId": "sess-a",
        "runtimeKind": "top-level",
        "parentActiveSessionId": "",
    }),
    "client-1",
  );
  assert!(root.get("parentSessionId").is_none());
  assert!(root.get("parentSessionPath").is_none());
  assert!(root.get("parentActiveSessionId").is_none());
  assert_eq!(sender["sessionName"], "kid");
  let empty = sender_endpoint_from_summary(&json!({ "sessionName": "" }), "client-1");
  assert!(empty.get("sessionName").is_none());
  let missing = sender_endpoint_from_summary(&json!({}), "client-1");
  assert!(missing.get("sessionName").is_none());
}

fn resident(worker_id: &str) -> Arc<ResidentWorker> {
  resident_with_token(worker_id, "t")
}

fn resident_with_token(worker_id: &str, token: &str) -> Arc<ResidentWorker> {
  ResidentWorker::new(
    worker_id.to_string(),
    DaemonWorkerDescriptor {
      version: 2,
      worker_id: worker_id.to_string(),
      pid: 1,
      process_start_id: None,
      socket_path: "/w.sock".to_string(),
      recovery_journal_path: "/w.jsonl".to_string(),
      orphan_process_journal_path: None,
      supervisor_socket_path: "/s.sock".to_string(),
      authentication_token: token.to_string(),
      worker_instance_id: None,
      root_active_session_id: worker_id.to_string(),
      owner_client_id: None,
      root_session_id: None,
      session_file: Some("/sessions/some-session.jsonl".to_string()),
      session_dir: None,
      created_at: "t".to_string(),
      updated_at: "t".to_string(),
      lifecycle: DaemonWorkerLifecycle::Ready,
      create_command: DurableDaemonCreateCommand {
        session_path: None,
        no_session: None,
        rest: Map::default(),
      },
      consecutive_failures: 0,
      stop_requested_at: None,
      archive_on_stop: None,
      last_failure_at: None,
      last_error: None,
      rest: Map::default(),
    },
    std::path::PathBuf::from("/d.json"),
  )
}

fn supervisor() -> Arc<Supervisor> {
  let dir = tempfile::TempDir::new().unwrap();
  Arc::new(
    Supervisor::new(SupervisorOptions {
      socket_path: dir.path().join("s.sock"),
      agent_dir: dir.path().join("agent"),
    })
    .unwrap(),
  )
}

fn send_command(target: &str, from: Option<&str>) -> DaemonCommand {
  send_command_with(target, from, None, None)
}

fn send_command_with(
  target: &str,
  from: Option<&str>,
  audience: Option<AgentMessageAudience>,
  worker_token: Option<&str>,
) -> DaemonCommand {
  DaemonCommand::SendMessage {
    id: Some("m1".to_string()),
    target_active_session_id: target.to_string(),
    message: "hello".to_string(),
    from_active_session_id: from.map(str::to_string),
    agent_origin: None,
    delivery_mode: None,
    audience,
    worker_token: worker_token.map(str::to_string),
    rest: Map::default(),
  }
}

async fn register_headless(supervisor: &Supervisor, session_id: &str) {
  let (outbound, _rx) = tokio::sync::mpsc::channel(1);
  let command = DaemonCommand::RegisterHeadlessParent {
    id: Some("h1".to_string()),
    session_id: session_id.to_string(),
    session_name: None,
    session_file: None,
    cwd: "/tmp".to_string(),
    rest: Map::default(),
  };
  let response = supervisor
    .handle_register_headless_parent(
      &command,
      "conn-h",
      &outbound,
      "h1",
      "register_headless_parent",
    )
    .await;
  assert!(response.success, "{response:?}");
}

/// A peer send authenticates the sender's worker token against the
/// resolved source resident; a missing, unknown, or mismatched token is
/// refused before any target lookup.
#[tokio::test]
async fn peer_send_authenticates_the_source_worker_token() {
  let supervisor = supervisor();
  supervisor
    .registry
    .insert(resident_with_token("src-1", "tok-src"))
    .await;
  supervisor
    .registry
    .insert(resident_with_token("dst-1", "tok-dst"))
    .await;
  for token in [None, Some("nope"), Some("tok-dst")] {
    let response = supervisor
      .handle_send_message(
        "m1",
        "cli-1",
        &send_command_with(
          "dst-1",
          Some("src-1"),
          Some(AgentMessageAudience::Peer),
          token,
        ),
      )
      .await;
    assert!(!response.success, "{response:?}");
    assert_eq!(
      response.error.as_deref(),
      Some("Worker authentication failed")
    );
  }
}

/// A peer target that is a registered headless parent is not
/// worker-addressable; the peer send reports it as unknown after the
/// sender authenticates.
#[tokio::test]
async fn peer_send_rejects_a_headless_target() {
  let supervisor = supervisor();
  supervisor
    .registry
    .insert(resident_with_token("src-1", "tok-src"))
    .await;
  register_headless(&supervisor, "headless-1").await;
  let response = supervisor
    .handle_send_message(
      "m1",
      "cli-1",
      &send_command_with(
        "headless-1",
        Some("src-1"),
        Some(AgentMessageAudience::Peer),
        Some("tok-src"),
      ),
    )
    .await;
  assert!(!response.success, "{response:?}");
  assert_eq!(
    response.error.as_deref(),
    Some("Unknown active session: headless-1")
  );
}

/// A headless source has no worker token and cannot use peer delivery.
#[tokio::test]
async fn peer_send_rejects_a_headless_source() {
  let supervisor = supervisor();
  register_headless(&supervisor, "headless-1").await;
  let response = supervisor
    .handle_send_message(
      "m1",
      "cli-1",
      &send_command_with(
        "dst-1",
        Some("headless-1"),
        Some(AgentMessageAudience::Peer),
        Some("tok-src"),
      ),
    )
    .await;
  assert!(!response.success, "{response:?}");
  assert_eq!(
    response.error.as_deref(),
    Some("Worker authentication failed")
  );
}

/// An unknown target answers with the TS unknown-session error, with
/// the request id and command echoed on the failure response.
#[tokio::test]
async fn unknown_target_answers_with_the_ts_error() {
  let supervisor = supervisor();
  let response = supervisor
    .handle_send_message("m1", "cli-1", &send_command("no-such-session", None))
    .await;
  assert!(!response.success, "{response:?}");
  assert_eq!(response.id.as_deref(), Some("m1"));
  assert_eq!(response.command, "send_message");
  assert_eq!(
    response.error.as_deref(),
    Some("Unknown active session: no-such-session")
  );
}

/// The source resolves before the target, so an unknown source fails
/// even when the target is resident.
#[tokio::test]
async fn unknown_source_fails_like_the_ts_source_lookup() {
  let supervisor = supervisor();
  supervisor.registry.insert(resident("target-1")).await;
  let response = supervisor
    .handle_send_message("m1", "cli-1", &send_command("target-1", Some("ghost")))
    .await;
  assert!(!response.success, "{response:?}");
  assert_eq!(
    response.error.as_deref(),
    Some("Unknown active session: ghost")
  );
}

/// A session cannot message itself (TS self-target guard).
#[tokio::test]
async fn self_target_is_refused() {
  let supervisor = supervisor();
  supervisor.registry.insert(resident("solo-1")).await;
  let response = supervisor
    .handle_send_message("m1", "cli-1", &send_command("solo-1", Some("solo-1")))
    .await;
  assert!(!response.success, "{response:?}");
  assert_eq!(
    response.error.as_deref(),
    Some("Agent messaging cannot target the sending session")
  );
}

/// A selector that names two saved sessions is ambiguous, and the
/// catalog's ambiguity error outranks the unknown-active-session miss
/// (TS preserves it for a2a senders).
#[tokio::test]
async fn ambiguous_saved_selector_carries_the_catalog_error() {
  let supervisor = supervisor();
  let sessions = crate::paths::sessions_dir(&supervisor.options.agent_dir).unwrap();
  std::fs::create_dir_all(&sessions).unwrap();
  for _ in 0..2 {
    let mut session = crate::session_store::SessionFile::create("/tmp", None, 0);
    session.append_session_info("twin");
    session.set_path(sessions.join(format!("{}.jsonl", session.session_id())));
    session.rewrite().unwrap();
  }
  let response = supervisor
    .handle_send_message("m1", "cli-1", &send_command("twin", None))
    .await;
  assert!(!response.success, "{response:?}");
  assert_eq!(
    response.error.as_deref(),
    Some("Ambiguous session selector \"twin\"")
  );
}

/// The ledger fallback selector: a child edge answers by name, by its
/// RLM child id, and by its persisted session id (the file stem), never
/// by a partial id.
#[test]
fn ledger_edges_match_by_name_child_id_and_session_id() {
  let edge = crate::rlm_ledger::RlmLedgerEdge {
    child_id: "sub-kid1".to_string(),
    parent: "/sessions/parent.jsonl".to_string(),
    child: "/artifacts/parent/sub-kid1/sess-kid.jsonl".to_string(),
    depth: 1,
    name: "kid".to_string(),
    deleted: None,
    deleted_usage: None,
  };
  for selector in ["kid", "sub-kid1", "sess-kid"] {
    assert!(ledger_edge_matches(&edge, selector), "{selector}");
  }
  assert!(!ledger_edge_matches(&edge, "ki"));
  assert!(!ledger_edge_matches(&edge, "parent.jsonl"));
}

/// Delivery routes `worker_deliver_message` to the resolved target with
/// a CLI-origin sender; the resident has no live worker connection, so
/// the route fails with the not-connected error (the arm reached the
/// routing stage with the right command).
#[tokio::test]
async fn delivery_routes_worker_deliver_message_to_the_target() {
  let supervisor = supervisor();
  supervisor.registry.insert(resident("target-1")).await;
  let response = supervisor
    .handle_send_message("m1", "cli-1", &send_command("target-1", None))
    .await;
  assert!(!response.success, "{response:?}");
  assert_eq!(
    response.error.as_deref(),
    Some("Session worker is not connected")
  );
}
