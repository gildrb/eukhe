use super::*;

#[test]
fn minted_grants_expire_in_ten_seconds_and_are_unique() {
  let first = mint_grant("inst-1", "abc123", PeerGrantPurpose::SessionClient);
  let second = mint_grant("inst-1", "abc123", PeerGrantPurpose::Worker);
  assert_ne!(first.grant_id, second.grant_id);
  assert_ne!(first.token, second.token);
  assert_eq!(first.purpose, "session_client");
  assert_eq!(second.purpose, "worker");
  assert_eq!(first.worker_instance_id, "inst-1");
  assert_eq!(first.active_session_id, "abc123");
  let expires = crate::util::iso_to_unix_ms(&first.expires_at).expect("iso expiry");
  let now = crate::util::now_ms();
  assert!(
    expires > now && expires <= now + PEER_TRANSPORT_GRANT_TTL_MS,
    "expiry inside the 10s TTL window: {expires} vs {now}"
  );
}

/// A supervisor over a fresh agent dir (kept alive by the returned
/// dir) whose spawn ledger records `bbb222` and `ccc333` as children
/// of `aaa111`; `ddd444` is another root. Each worker's session file
/// is `<sessions>/<worker id>.jsonl`.
async fn worker_ticket_supervisor() -> (tempfile::TempDir, Arc<Supervisor>) {
  let dir = tempfile::TempDir::new().unwrap();
  let agent_dir = dir.path().join("agent");
  let sessions_dir = agent_dir.join("sessions");
  std::fs::create_dir_all(&sessions_dir).unwrap();
  let supervisor = Arc::new(
    Supervisor::new(crate::supervisor::SupervisorOptions {
      socket_path: dir.path().join("s.sock"),
      agent_dir,
    })
    .unwrap(),
  );
  for id in ["aaa111", "bbb222", "ccc333", "ddd444"] {
    std::fs::write(
      sessions_dir.join(format!("{id}.jsonl")),
      format!("{{\"type\":\"session\",\"id\":\"{id}\"}}\n"),
    )
    .unwrap();
  }
  let ledger = supervisor.rlm_spawn_ledger_for(None).await.unwrap();
  for child in ["bbb222", "ccc333"] {
    ledger
      .append_spawn(&crate::rlm_ledger::RlmSpawnInput {
        child_id: format!("sub-{child}"),
        parent: sessions_dir
          .join("aaa111.jsonl")
          .to_string_lossy()
          .into_owned(),
        child: sessions_dir
          .join(format!("{child}.jsonl"))
          .to_string_lossy()
          .into_owned(),
        depth: 1,
        name: child.to_string(),
      })
      .unwrap();
  }
  (dir, supervisor)
}

/// The worker-peer ticket arm authenticates by worker token, refuses
/// self-targeting with the TS `send_message` string, and mints only
/// for the requester's parent or children (the kin check).
#[tokio::test]
async fn worker_peer_ticket_auth_and_self_target() {
  use crate::supervisor::registry::ResidentWorker;
  use eukhe_types::daemon::{
    DaemonWorkerDescriptor, DaemonWorkerLifecycle, DurableDaemonCreateCommand,
  };

  let (dir, supervisor) = worker_ticket_supervisor().await;
  let sessions_dir = dir.path().join("agent").join("sessions");
  let tokenized = |worker_id: &str, token: &str| {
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
        session_file: Some(
          sessions_dir
            .join(format!("{worker_id}.jsonl"))
            .to_string_lossy()
            .into_owned(),
        ),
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
  };
  // An unknown token answers with the TS auth error.
  let rejected = supervisor
    .handle_get_worker_peer_transport("t1", "get_worker_peer_transport", "nope", "aaa111", None)
    .await;
  assert!(!rejected.success, "{rejected:?}");
  assert_eq!(
    rejected.error.as_deref(),
    Some("Worker authentication failed")
  );
  // A known requester targeting itself answers with the TS
  // self-target string.
  supervisor
    .registry
    .insert(tokenized("aaa111", "tok-a"))
    .await;
  let self_target = supervisor
    .handle_get_worker_peer_transport("t2", "get_worker_peer_transport", "tok-a", "aaa111", None)
    .await;
  assert!(!self_target.success, "{self_target:?}");
  assert_eq!(
    self_target.error.as_deref(),
    Some("Agent messaging cannot target the sending session")
  );
  // A known requester with an unknown target answers with the TS
  // unknown-session error.
  let unknown = supervisor
    .handle_get_worker_peer_transport(
      "t3",
      "get_worker_peer_transport",
      "tok-a",
      "no-such-session",
      None,
    )
    .await;
  assert!(!unknown.success, "{unknown:?}");
  assert_eq!(
    unknown.error.as_deref(),
    Some("Unknown active session: no-such-session")
  );
  // A different resident without a live worker connection reaches
  // the mint path and answers with the not-connected state.
  let target = tokenized("bbb222", "tok-b");
  target
    .peer_transport_capable
    .store(true, std::sync::atomic::Ordering::SeqCst);
  supervisor.registry.insert(target).await;
  let reachable = supervisor
    .handle_get_worker_peer_transport("t4", "get_worker_peer_transport", "tok-a", "bbb222", None)
    .await;
  assert!(!reachable.success, "{reachable:?}");
  assert_eq!(
    reachable.error.as_deref(),
    Some("Session worker is recovering")
  );
  let starting = tokenized("ccc333", "tok-c");
  starting
    .peer_transport_capable
    .store(true, std::sync::atomic::Ordering::SeqCst);
  let (cmd_tx, _cmd_rx) = tokio::sync::mpsc::channel(1);
  *starting.cmd_tx.lock().await = Some(cmd_tx);
  supervisor.registry.insert(starting).await;
  let starting = supervisor
    .handle_get_worker_peer_transport("t5", "get_worker_peer_transport", "tok-a", "ccc333", None)
    .await;
  assert!(!starting.success, "{starting:?}");
  assert_eq!(
    starting.error.as_deref(),
    Some("Session worker is starting")
  );
  // Another root is no kin of the requester: refused before any mint.
  supervisor
    .registry
    .insert(tokenized("ddd444", "tok-d"))
    .await;
  let stranger = supervisor
    .handle_get_worker_peer_transport("t6", "get_worker_peer_transport", "tok-a", "ddd444", None)
    .await;
  assert!(!stranger.success, "{stranger:?}");
  assert_eq!(
    stranger.error.as_deref(),
    Some("Cannot message ddd444: agents message only their parent and their own children")
  );
  // The same non-kin target under the peer audience skips the kin
  // gate and reaches the transport capability check.
  let peer = supervisor
    .handle_get_worker_peer_transport(
      "t7",
      "get_worker_peer_transport",
      "tok-a",
      "ddd444",
      Some(AgentMessageAudience::Peer),
    )
    .await;
  assert!(!peer.success, "{peer:?}");
  assert_eq!(
    peer.error.as_deref(),
    Some("Session worker does not support direct peer transport")
  );
}

#[test]
fn worker_states_match_ts_names() {
  use crate::supervisor::registry::RoutePhase;
  use DaemonWorkerLifecycle as L;
  let connected = RoutePhase::Connected {
    session_ready: true,
  };
  let disconnected = RoutePhase::Disconnected;
  assert_eq!(
    effective_worker_state(connected, L::Ready, true),
    "stopping"
  );
  assert_eq!(
    effective_worker_state(connected, L::Failed, false),
    "failed"
  );
  assert_eq!(
    effective_worker_state(disconnected, L::Ready, false),
    "recovering"
  );
  assert_eq!(effective_worker_state(connected, L::Ready, false), "ready");
  assert_eq!(
    effective_worker_state(connected, L::Starting, false),
    "starting"
  );
  assert_eq!(
    effective_worker_state(disconnected, L::Recovering, false),
    "recovering"
  );
  assert_eq!(
    effective_worker_state(RoutePhase::Retired, L::Ready, false),
    "stopping"
  );
}
