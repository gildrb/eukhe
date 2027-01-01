use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use eukhe_core::orchestration::child_workspace::{
  CheckOutcome, CheckRun, ScopedHandback, WorkspaceDrift, WorkspaceMode,
};
use eukhe_core::orchestration::children::{
  RlmChildCancelRequest, RlmChildCheckRequest, RlmChildDeleteRequest, RlmChildHandbackRequest,
  RlmChildIdentity, RlmChildOutcome, RlmChildPromptRequest, RlmChildRunState, RlmChildSpawnRequest,
  RlmChildWaitRequest, RlmRenameRequest, RlmRenameTarget, RlmSubagentHost,
};
use eukhe_platform::transport::bind_transport;
use eukhe_types::daemon::agent_tree::{CheckPhase, CheckPlace};
use eukhe_types::daemon::WorkerLiveness;
use eukhe_types::input_origin::ChildFailure;
use eukhe_types::pi_ai::StreamFailureKind;
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

use super::super::{ParentIdentity, SupervisorChildSessions};
use crate::protocol::{response_failure, response_success};

const CHILD_SESSION: &str = "0192a000-0000-7000-8000-00000000c001";

#[derive(Default)]
struct Supervisor {
  commands: Vec<Value>,
  resident: Vec<Value>,
  child_unhosted: bool,
  outcome: Option<RlmChildRunState>,
  overloaded_child: Option<WorkerLiveness>,
  leader_response: Option<bool>,
  leader_read: Arc<tokio::sync::Notify>,
}

type Shared = Arc<Mutex<Supervisor>>;

fn lock(shared: &Shared) -> std::sync::MutexGuard<'_, Supervisor> {
  shared
    .lock()
    .unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn answer(shared: &Shared, id: &str, command: &Value) -> crate::protocol::DaemonResponse {
  let command_type = command["type"].as_str().unwrap_or_default();
  lock(shared).commands.push(command.clone());
  match command_type {
    "list" => {
      let sessions = lock(shared).resident.clone();
      response_success(
        Some(id),
        command_type,
        Some(json!({ "sessions": sessions })),
      )
    }
    "create" => response_success(
      Some(id),
      command_type,
      Some(json!({
          "activeSessionId": "child-live",
          "sessionId": command["config"]["sessionId"],
          "sessionName": command["name"],
      })),
    ),
    "kill" if command["activeSessionId"] == "gone" => {
      response_failure(Some(id), command_type, "Unknown active session: gone", None)
    }
    "rename" if command["activeSessionId"] == "child-passivated" => response_failure(
      Some(id),
      command_type,
      "Unknown active session: child-passivated",
      None,
    ),
    "get_state" | "get_run_outcome" if lock(shared).overloaded_child.is_some() => response_failure(
      Some(id),
      command_type,
      "Session worker child-live is overloaded; retry later",
      Some(eukhe_types::daemon::DaemonErrorInfo::WorkerOverloaded),
    ),
    "get_worker_liveness" => match lock(shared).overloaded_child {
      Some(liveness) => response_success(
        Some(id),
        command_type,
        Some(json!({ "liveness": liveness })),
      ),
      None => response_failure(Some(id), command_type, "unexpected liveness probe", None),
    },
    "get_state" | "get_session_stats" if lock(shared).child_unhosted => response_failure(
      Some(id),
      command_type,
      &format!(
        "Unknown active session: {}",
        command["activeSessionId"].as_str().unwrap_or_default()
      ),
      None,
    ),
    "prompt"
      if command["rlmFirstPrompt"] == CHILD_SESSION && lock(shared).leader_response.is_some() =>
    {
      response_success(
        Some(id),
        command_type,
        Some(json!({"rlmFirstPrompt": {"submission": 7}})),
      )
    }
    "get_state" if command["rlmFirstPrompt"]["submission"] == 7 => {
      let state = lock(shared);
      state.leader_read.notify_one();
      response_success(
        Some(id),
        command_type,
        Some(json!({"busy": true, "rlmFirstPrompt": state.leader_response})),
      )
    }
    "prompt" | "wait_for_idle" | "abort" | "kill" | "rename" => {
      response_success(Some(id), command_type, None)
    }
    "get_state" => response_success(
      Some(id),
      command_type,
      Some(json!({ "isStreaming": false, "sessionActions": { "queuedCount": 0 } })),
    ),
    "get_run_outcome" => {
      let state = lock(shared)
        .outcome
        .clone()
        .unwrap_or_else(|| RlmChildRunState::Answered {
          answer_preview: Some("the child final answer".to_owned()),
        });
      let outcome = match state {
        RlmChildRunState::Running => RlmChildOutcome::Running {
          progress: Some(7),
          paused: false,
        },
        RlmChildRunState::Idle { pending_jobs } => RlmChildOutcome::Idle {
          pending_jobs,
          progress: Some(7),
          paused: false,
        },
        RlmChildRunState::Answered { answer_preview } => RlmChildOutcome::Answered {
          answer_preview,
          progress: Some(7),
          answer: None,
          paused: false,
          acceptance: None,
          items: None,
        },
        RlmChildRunState::Failed { failure, error } => RlmChildOutcome::Failed {
          failure,
          error,
          progress: Some(7),
          paused: false,
          acceptance: None,
          items: None,
        },
      };
      response_success(
        Some(id),
        command_type,
        Some(serde_json::to_value(outcome).unwrap()),
      )
    }
    "get_session_stats" => response_success(
      Some(id),
      command_type,
      Some(json!({
          "tokens": { "input": 10, "output": 5, "cacheRead": 0, "cacheWrite": 0, "total": 15 },
          "cost": 0.25,
      })),
    ),
    other => response_failure(Some(id), other, "unexpected command", None),
  }
}

async fn serve_fake_supervisor(shared: Shared, socket: &Path) {
  let listener = bind_transport(socket, eukhe_bend::rules::fsmode::peer_verdict)
    .await
    .unwrap();
  tokio::spawn(async move {
    while let Ok(stream) = listener.accept().await {
      let shared = Arc::clone(&shared);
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
          if reader.read_line(&mut line).await.unwrap_or(0) == 0 {
            return;
          }
          let value: Value = serde_json::from_str(line.trim()).unwrap();
          let id = value["id"].as_str().unwrap_or_default().to_owned();
          let response = answer(&shared, &id, &value["command"]);
          let mut line = serde_json::to_string(&response).unwrap();
          line.push('\n');
          if writer.write_all(line.as_bytes()).await.is_err() {
            return;
          }
        }
      });
    }
  });
}

async fn host(shared: &Shared, agent_dir: &std::path::Path) -> SupervisorChildSessions {
  let socket = agent_dir.join("supervisor.sock");
  serve_fake_supervisor(Arc::clone(shared), &socket).await;
  let sessions = SupervisorChildSessions::new(
    Arc::new(crate::supervisor_link::SupervisorLink::new(socket)),
    agent_dir.to_path_buf(),
    "parent-live".to_owned(),
  );
  sessions.set_identity(ParentIdentity {
    model: Some("mock/mock-1".to_owned()),
    cwd: Some(agent_dir.to_string_lossy().into_owned()),
    session_id: Some("parent-session".to_owned()),
    ..ParentIdentity::with_default_depth()
  });
  sessions
}

fn spawn_request() -> RlmChildSpawnRequest {
  RlmChildSpawnRequest {
    idempotency_key: "rlm:7:spawn".to_owned(),
    child: RlmChildIdentity {
      rlm_child_id: "sub-0192a000".to_owned(),
      session_id: CHILD_SESSION.to_owned(),
    },
    name: "worker-a".to_owned(),
    prompt: "Investigate".to_owned(),
    model: None,
    thinking: None,
    depth: 1,
    max_depth: 3,
    spawned_by_request_id: Some("call-1".to_owned()),
    parent_task_id: "7".to_owned(),
    workspace: WorkspaceMode::Shared,
    worker: false,
    acceptance: None,
    tree: None,
  }
}

fn commands_of(shared: &Shared, command_type: &str) -> Vec<Value> {
  lock(shared)
    .commands
    .iter()
    .filter(|command| command["type"] == command_type)
    .cloned()
    .collect()
}

#[tokio::test]
async fn spawn_creates_once_under_the_requested_session_id() {
  let dir = tempfile::tempdir().unwrap();
  let shared = Shared::default();
  let sessions = host(&shared, dir.path()).await;
  let first = sessions.spawn(spawn_request()).await.unwrap();
  let again = sessions.spawn(spawn_request()).await.unwrap();
  assert_eq!(first, again);
  assert_eq!(first.active_session_id, "child-live");
  assert_eq!(first.session_id, CHILD_SESSION);
  assert_eq!(first.session_name, "worker-a");
  let creates = commands_of(&shared, "create");
  assert_eq!(creates.len(), 1);
  assert_eq!(creates[0]["config"]["sessionId"], CHILD_SESSION);
  assert_eq!(creates[0]["config"]["rlmDepth"], 1);
  assert_eq!(creates[0]["config"]["rlmMaxDepth"], 3);
  assert_eq!(creates[0]["config"]["spawnedByRequestId"], "call-1");
}

#[tokio::test]
async fn spawn_carries_the_parents_cvar_family() {
  use eukhe_core::resources::settings::cvar::{AgentLayer, Set, Sets};
  let dir = tempfile::tempdir().unwrap();
  let shared = Shared::default();
  let sessions = host(&shared, dir.path()).await;
  let family = vec![AgentLayer {
    profile: Sets::default(),
    sets: Sets(vec![Set {
      id: "transport".to_owned(),
      value: json!("sse"),
    }]),
  }];
  let source = family.clone();
  sessions.set_parent_cvar_family_source(Arc::new(move || source.clone()));
  sessions.spawn(spawn_request()).await.unwrap();
  let creates = commands_of(&shared, "create");
  assert_eq!(
    creates[0]["config"]["cvarFamily"],
    serde_json::to_value(family).unwrap()
  );
}

#[tokio::test]
async fn a_restarted_parent_finds_its_resident_child() {
  let dir = tempfile::tempdir().unwrap();
  let shared = Shared::default();
  lock(&shared).resident.push(json!({
      "activeSessionId": "child-still-live",
      "sessionId": CHILD_SESSION,
      "sessionName": "worker-a",
  }));
  let sessions = host(&shared, dir.path()).await;
  let child = sessions.spawn(spawn_request()).await.unwrap();
  assert_eq!(child.active_session_id, "child-still-live");
  assert_eq!(commands_of(&shared, "create").len(), 0);
}

#[tokio::test]
async fn same_cwd_follower_starts_on_response_while_leader_is_busy() -> anyhow::Result<()> {
  let dir = tempfile::tempdir()?;
  let shared = Shared::default();
  lock(&shared).leader_response = Some(false);
  let sessions = host(&shared, dir.path()).await;
  let leader = spawn_request();
  let mut sibling = spawn_request();
  sibling.child.session_id = "0192a000-0000-7000-8000-00000000c002".to_owned();
  sibling.child.rlm_child_id = "sub-0192a001".to_owned();
  sibling.idempotency_key = "rlm:8:spawn".to_owned();
  sessions.spawn(leader.clone()).await?;
  sessions.spawn(sibling.clone()).await?;
  let prompt = |key: &str, spawn: RlmChildSpawnRequest| {
    RlmChildPromptRequest::task(
      key.to_owned(),
      spawn.child.session_id,
      spawn.child.rlm_child_id,
      spawn.prompt,
    )
  };
  sessions.prompt(prompt("rlm:7:prompt", leader)).await?;
  let mut follow = sessions.prompt(prompt("rlm:8:prompt", sibling));
  let timeout = std::time::Duration::from_secs(3);
  let probe = Arc::clone(&lock(&shared).leader_read);
  for _ in 0..2 {
    assert!(futures::poll!(follow.as_mut()).is_pending());
    tokio::time::timeout(timeout, probe.notified()).await?;
  }
  assert_eq!(commands_of(&shared, "prompt").len(), 1);
  assert_eq!(
    commands_of(&shared, "get_session_stats"),
    Vec::<Value>::new()
  );
  lock(&shared).leader_response = Some(true);
  tokio::time::timeout(timeout, follow).await??;
  assert_eq!(commands_of(&shared, "prompt").len(), 2);
  Ok(())
}

#[tokio::test]
async fn keyed_calls_run_once_and_a_settled_child_reports() {
  let dir = tempfile::tempdir().unwrap();
  let shared = Shared::default();
  let sessions = host(&shared, dir.path()).await;
  sessions.spawn(spawn_request()).await.unwrap();

  let prompt = RlmChildPromptRequest::task(
    "rlm:7:prompt".to_owned(),
    CHILD_SESSION.to_owned(),
    "sub-0192a000".to_owned(),
    "Investigate".to_owned(),
  );
  sessions.prompt(prompt.clone()).await.unwrap();
  sessions.prompt(prompt).await.unwrap();
  let prompts = commands_of(&shared, "prompt");
  assert_eq!(prompts.len(), 1);
  assert_eq!(prompts[0]["activeSessionId"], "child-live");
  assert_eq!(prompts[0]["admissionId"], "rlm:7:prompt");

  let observed = sessions
    .wait_settled(RlmChildWaitRequest {
      session_id: CHILD_SESSION.to_owned(),
      rlm_child_id: "sub-0192a000".to_owned(),
      timeout_ms: 10,
    })
    .await
    .unwrap();
  assert_eq!(
    observed.state.run_state(),
    RlmChildRunState::Answered {
      answer_preview: Some("the child final answer".to_owned()),
    }
  );
  let usage = observed.usage.unwrap();
  assert_eq!((usage.input, usage.output, usage.total_tokens), (10, 5, 15));
  assert!((usage.cost.total - 0.25).abs() < f64::EPSILON);

  let cancel = RlmChildCancelRequest {
    idempotency_key: "rlm:7:cancel".to_owned(),
    session_id: CHILD_SESSION.to_owned(),
  };
  sessions.cancel(cancel.clone()).await.unwrap();
  sessions.cancel(cancel).await.unwrap();
  assert_eq!(commands_of(&shared, "abort").len(), 1);

  let delete = RlmChildDeleteRequest {
    idempotency_key: "rlm:7:delete".to_owned(),
    session_id: CHILD_SESSION.to_owned(),
    rlm_child_id: "sub-0192a000".to_owned(),
  };
  sessions.delete(delete.clone()).await.unwrap();
  sessions.delete(delete).await.unwrap();
  let kills = commands_of(&shared, "kill");
  assert_eq!(kills.len(), 1);
  assert_eq!(kills[0]["rlmLedgerDelete"], "user");
  assert_eq!(kills[0]["rlmChildId"], "sub-0192a000");
}

fn write_child_display(agent_dir: &std::path::Path, status: &str) {
  let child_dir = agent_dir
    .join("session-artifacts")
    .join("parent-session")
    .join("sub-0192a000");
  std::fs::create_dir_all(&child_dir).unwrap();
  std::fs::write(
    child_dir.join("rlm-subagent.json"),
    json!({
        "type": "rlm_subagent",
        "childId": "sub-0192a000",
        "sessionName": "worker-a",
        "sessionDir": child_dir.to_string_lossy(),
        "status": status,
    })
    .to_string(),
  )
  .unwrap();
}

fn resumed_wait() -> RlmChildWaitRequest {
  RlmChildWaitRequest {
    session_id: CHILD_SESSION.to_owned(),
    rlm_child_id: "sub-0192a000".to_owned(),
    timeout_ms: 10,
  }
}

#[tokio::test]
async fn a_resumed_watch_fails_a_child_whose_run_was_interrupted() {
  let dir = tempfile::tempdir().unwrap();
  let shared = Shared::default();
  write_child_display(dir.path(), "running");
  let sessions = host(&shared, dir.path()).await;
  let observed = sessions.wait_settled(resumed_wait()).await.unwrap();
  assert_eq!(
    observed.state.run_state(),
    RlmChildRunState::Failed {
      failure: ChildFailure::Interrupted,
      error: super::INTERRUPTED_ERROR.to_owned(),
    }
  );
  let display = crate::rlm_ledger::read_rlm_subagent_display(
    &dir
      .path()
      .join("session-artifacts")
      .join("parent-session")
      .join("sub-0192a000"),
  )
  .unwrap();
  assert_eq!(display.status, crate::rlm_ledger::DisplayStatus::Running);
}

#[tokio::test]
async fn a_resumed_watch_leaves_an_unhosted_interrupted_child_passive() {
  let dir = tempfile::tempdir().unwrap();
  let shared = Shared::default();
  lock(&shared).child_unhosted = true;
  write_child_display(dir.path(), "running");
  let sessions = host(&shared, dir.path()).await;
  let observed = sessions.wait_settled(resumed_wait()).await.unwrap();
  assert_eq!(
    observed.state.run_state(),
    RlmChildRunState::Failed {
      failure: ChildFailure::Interrupted,
      error: super::INTERRUPTED_ERROR.to_owned(),
    }
  );
  assert_eq!(observed.usage, None);
  assert_eq!(commands_of(&shared, "get_state").len(), 1);
  assert!(
    commands_of(&shared, "wait_for_idle").is_empty(),
    "the resumed watch must not wake an unhosted child"
  );
}

#[tokio::test]
async fn a_resumed_watch_settles_a_completed_child() {
  let dir = tempfile::tempdir().unwrap();
  let shared = Shared::default();
  write_child_display(dir.path(), "completed");
  let sessions = host(&shared, dir.path()).await;
  let observed = sessions.wait_settled(resumed_wait()).await.unwrap();
  assert_eq!(
    observed.state.run_state(),
    RlmChildRunState::Answered {
      answer_preview: Some("the child final answer".to_owned()),
    }
  );
}

#[tokio::test]
async fn an_idle_child_with_a_pending_job_is_not_settled() {
  let dir = tempfile::tempdir().unwrap();
  let shared = Shared::default();
  lock(&shared).outcome = Some(RlmChildRunState::Idle { pending_jobs: 1 });
  let sessions = host(&shared, dir.path()).await;
  sessions.spawn(spawn_request()).await.unwrap();
  write_child_display(dir.path(), "running");
  let observed = sessions.wait_settled(resumed_wait()).await.unwrap();
  assert_eq!(
    observed.state.run_state(),
    RlmChildRunState::Idle { pending_jobs: 1 }
  );
  let display = crate::rlm_ledger::read_rlm_subagent_display(
    &dir
      .path()
      .join("session-artifacts")
      .join("parent-session")
      .join("sub-0192a000"),
  )
  .unwrap();
  assert_eq!(display.status, crate::rlm_ledger::DisplayStatus::Running);
}

#[tokio::test]
async fn a_child_run_ended_by_a_provider_error_settles_failed() {
  let dir = tempfile::tempdir().unwrap();
  let shared = Shared::default();
  let failed = RlmChildRunState::Failed {
    failure: ChildFailure::Provider {
      kind: StreamFailureKind::Auth,
    },
    error: "401 OAuth access token has expired".to_owned(),
  };
  lock(&shared).outcome = Some(failed.clone());
  let sessions = host(&shared, dir.path()).await;
  sessions.spawn(spawn_request()).await.unwrap();
  write_child_display(dir.path(), "running");
  let observed = sessions.wait_settled(resumed_wait()).await.unwrap();
  assert_eq!(observed.state.run_state(), failed);
  let display = crate::rlm_ledger::read_rlm_subagent_display(
    &dir
      .path()
      .join("session-artifacts")
      .join("parent-session")
      .join("sub-0192a000"),
  )
  .unwrap();
  assert_eq!(display.status, crate::rlm_ledger::DisplayStatus::Running);
}

#[tokio::test]
async fn a_live_child_whose_probes_fail_is_a_failed_poll() {
  let dir = tempfile::tempdir().unwrap();
  let shared = Shared::default();
  lock(&shared).overloaded_child = Some(WorkerLiveness::Live);
  let sessions = host(&shared, dir.path()).await;
  let failed = sessions
    .wait_settled(resumed_wait())
    .await
    .expect_err("a live child's failed probe fails the poll");
  assert!(format!("{failed:#}").contains("overloaded"), "{failed:#}");
  assert_eq!(commands_of(&shared, "get_worker_liveness").len(), 1);
}

#[tokio::test]
async fn a_child_whose_worker_is_gone_settles_failed() {
  let dir = tempfile::tempdir().unwrap();
  let shared = Shared::default();
  lock(&shared).overloaded_child = Some(WorkerLiveness::Gone);
  let sessions = host(&shared, dir.path()).await;
  let observed = sessions.wait_settled(resumed_wait()).await.unwrap();
  assert_eq!(
    observed.state.run_state(),
    RlmChildRunState::Failed {
      failure: ChildFailure::WorkerExited,
      error: super::WORKER_EXITED_ERROR.to_owned(),
    }
  );
}

#[tokio::test]
async fn retirement_holds_a_late_exit_until_the_parent_resumes() {
  let dir = tempfile::tempdir().unwrap();
  let shared = Shared::default();
  lock(&shared).overloaded_child = Some(WorkerLiveness::Gone);
  let sessions = host(&shared, dir.path()).await;
  let exit = sessions.wait_settled(resumed_wait()).await.unwrap();
  let (finish, pending) = tokio::sync::oneshot::channel();
  let mut probe = std::pin::pin!(sessions.inner.admit_probe(async { Ok(pending.await?) }));
  assert!(futures::poll!(&mut probe).is_pending());
  let retirement = sessions
    .close_durable_children(
      &[CHILD_SESSION.to_owned()],
      crate::rlm_children::ChildCloseReason::Replaced,
    )
    .await
    .unwrap();
  finish.send(exit).unwrap();
  assert!(
    futures::poll!(&mut probe).is_pending(),
    "the retiring parent woke"
  );
  drop(retirement);
  assert!(matches!(
    probe.await.unwrap().state,
    RlmChildOutcome::Failed {
      failure: ChildFailure::WorkerExited,
      ..
    }
  ));
}

#[tokio::test]
async fn deleting_a_child_no_worker_answers_is_a_no_op() {
  let dir = tempfile::tempdir().unwrap();
  let shared = Shared::default();
  let sessions = host(&shared, dir.path()).await;
  sessions
    .delete(RlmChildDeleteRequest {
      idempotency_key: "rlm:9:delete".to_owned(),
      session_id: "gone".to_owned(),
      rlm_child_id: "sub-gone".to_owned(),
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn stopping_a_child_kills_its_worker_once_and_keeps_its_session() {
  let dir = tempfile::tempdir().unwrap();
  let shared = Shared::default();
  let sessions = host(&shared, dir.path()).await;
  sessions.spawn(spawn_request()).await.unwrap();
  let stop = RlmChildCancelRequest {
    idempotency_key: "rlm:7:stop".to_owned(),
    session_id: CHILD_SESSION.to_owned(),
  };
  sessions.stop(stop.clone()).await.unwrap();
  sessions.stop(stop).await.unwrap();
  let kills = commands_of(&shared, "kill");
  assert_eq!(kills.len(), 1, "{kills:?}");
  assert_eq!(kills[0]["activeSessionId"], "child-live");
  assert_eq!(kills[0].get("rlmLedgerDelete"), None);
  sessions
    .stop(RlmChildCancelRequest {
      idempotency_key: "rlm:9:stop".to_owned(),
      session_id: "gone".to_owned(),
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn the_task_prompt_lands_as_the_parents_spawn_kickoff() {
  let dir = tempfile::tempdir().unwrap();
  let shared = Shared::default();
  let sessions = host(&shared, dir.path()).await;
  sessions.set_parent_name_source(Arc::new(|| Some("orchestrator".to_owned())));
  sessions.spawn(spawn_request()).await.unwrap();
  sessions
    .prompt(RlmChildPromptRequest::task(
      "rlm:7:prompt".to_owned(),
      CHILD_SESSION.to_owned(),
      "sub-0192a000".to_owned(),
      "Investigate".to_owned(),
    ))
    .await
    .unwrap();
  let prompts = commands_of(&shared, "prompt");
  let [prompt] = prompts.as_slice() else {
    panic!("one prompt: {prompts:?}");
  };
  assert_eq!(prompt["message"], "[task from parent]\n\nInvestigate");
  let row = &prompt["customMessage"];
  assert_eq!(row["role"], "custom");
  assert_eq!(row["customType"], "agent_message");
  assert_eq!(row["content"], "[task from parent]\n\nInvestigate");
  assert_eq!(row["display"], true);
  assert_eq!(
    row["details"],
    json!({
        "id": "spawn:sub-0192a000",
        "message": "Investigate",
        "deliveryKind": "task",
        "from": {
            "activeSessionId": "parent-live",
            "sessionId": "parent-session",
            "sessionName": "orchestrator",
        },
        "fromRelationship": "parent",
    })
  );
}

#[tokio::test]
async fn a_prompt_waits_out_a_supervisor_restart() {
  let dir = tempfile::tempdir().unwrap();
  let shared = Shared::default();
  let socket = dir.path().join("supervisor.sock");
  drop(crate::socket::bind_dead_socket(&socket));
  let sessions = SupervisorChildSessions::new(
    Arc::new(crate::supervisor_link::SupervisorLink::new(socket.clone())),
    dir.path().to_path_buf(),
    "parent-live".to_owned(),
  );
  sessions.set_identity(ParentIdentity {
    model: Some("mock/mock-1".to_owned()),
    cwd: Some(dir.path().to_string_lossy().into_owned()),
    session_id: Some("parent-session".to_owned()),
    ..ParentIdentity::with_default_depth()
  });
  let mut prompt = sessions.prompt(RlmChildPromptRequest::task(
    "rlm:7:prompt".to_owned(),
    CHILD_SESSION.to_owned(),
    "sub-0192a000".to_owned(),
    "Investigate".to_owned(),
  ));
  assert!(
    futures::poll!(prompt.as_mut()).is_pending(),
    "a prompt against a down supervisor waits for it"
  );
  assert_eq!(commands_of(&shared, "prompt").len(), 0);
  std::fs::remove_file(&socket).unwrap();
  serve_fake_supervisor(Arc::clone(&shared), &socket).await;
  prompt.await.unwrap();
  let prompts = commands_of(&shared, "prompt");
  assert_eq!(prompts.len(), 1, "{prompts:?}");
  assert_eq!(prompts[0]["admissionId"], "rlm:7:prompt");
}

#[tokio::test]
async fn rename_routes_self_and_child_renames_through_the_supervisor() {
  let dir = tempfile::tempdir().unwrap();
  let shared = Shared::default();
  lock(&shared).resident.push(json!({
      "activeSessionId": "child-passivated",
      "sessionId": CHILD_SESSION,
      "sessionName": "worker-a",
  }));
  let sessions = host(&shared, dir.path()).await;
  sessions.spawn(spawn_request()).await.unwrap();

  for selector in [None, Some("parent-live".to_owned())] {
    sessions
      .rename(RlmRenameRequest {
        name: "lead".to_owned(),
        target: RlmRenameTarget::Session { selector },
      })
      .await
      .unwrap();
  }
  let refused = sessions
    .rename(RlmRenameRequest {
      name: "lead".to_owned(),
      target: RlmRenameTarget::Session {
        selector: Some("someone-else".to_owned()),
      },
    })
    .await
    .unwrap_err();
  assert_eq!(
    refused.to_string(),
    "rlm.rename can only rename the current session or one of its direct children"
  );
  sessions
    .rename(RlmRenameRequest {
      name: "bench-runner".to_owned(),
      target: RlmRenameTarget::Child {
        session_id: CHILD_SESSION.to_owned(),
      },
    })
    .await
    .unwrap();

  let renames = commands_of(&shared, "rename");
  let routed: Vec<(&str, &str, Option<&str>)> = renames
    .iter()
    .map(|command| {
      (
        command["activeSessionId"].as_str().unwrap_or_default(),
        command["name"].as_str().unwrap_or_default(),
        command["renamedBy"].as_str(),
      )
    })
    .collect();
  assert_eq!(
    routed,
    [
      ("parent-live", "lead", None),
      ("parent-live", "lead", None),
      ("child-passivated", "bench-runner", Some("parent")),
      (CHILD_SESSION, "bench-runner", Some("parent")),
    ]
  );
}

fn files_under(dir: &Path) -> BTreeMap<String, String> {
  let mut files = BTreeMap::new();
  let mut pending = vec![dir.to_path_buf()];
  while let Some(next) = pending.pop() {
    for entry in std::fs::read_dir(&next).unwrap() {
      let path = entry.unwrap().path();
      if matches!(
        path.file_name().and_then(|name| name.to_str()),
        Some(".jj" | ".git")
      ) {
        continue;
      }
      if path.is_dir() {
        pending.push(path);
      } else {
        let relative = path
          .strip_prefix(dir)
          .unwrap()
          .to_string_lossy()
          .into_owned();
        files.insert(relative, std::fs::read_to_string(&path).unwrap());
      }
    }
  }
  files
}

fn file_map(entries: &[(&str, &str)]) -> BTreeMap<String, String> {
  entries
    .iter()
    .map(|(path, body)| ((*path).to_owned(), (*body).to_owned()))
    .collect()
}

async fn spawn_isolated(
  agent_dir: &Path,
  parent: &Path,
) -> (SupervisorChildSessions, std::path::PathBuf) {
  let parent_files = file_map(&[
    (".gitignore", "target/\n"),
    ("a.txt", "a0"),
    ("b.txt", "b0"),
    ("c.txt", "c0"),
    ("target/x", "build output"),
  ]);
  std::fs::create_dir_all(agent_dir).unwrap();
  for (path, body) in &parent_files {
    let path = parent.join(path);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, body).unwrap();
  }
  let shared = Shared::default();
  let sessions = host(&shared, agent_dir).await;
  sessions.set_identity(ParentIdentity {
    model: Some("mock/mock-1".to_owned()),
    cwd: Some(parent.to_string_lossy().into_owned()),
    session_id: Some("parent-session".to_owned()),
    ..ParentIdentity::with_default_depth()
  });
  sessions
    .spawn(RlmChildSpawnRequest {
      workspace: WorkspaceMode::Isolated,
      ..spawn_request()
    })
    .await
    .unwrap();
  let root = agent_dir
    .with_file_name("agent-work")
    .join("workspaces")
    .join("parent-session")
    .join("sub-0192a000");
  let tree = root.join("tree");
  let cwds: Vec<Value> = commands_of(&shared, "create")
    .iter()
    .map(|create| create["config"]["cwd"].clone())
    .collect();
  assert_eq!(cwds, [json!(tree.to_string_lossy())]);
  assert_eq!(
    (
      tree.join(".jj").is_dir(),
      tree.join(".git").exists(),
      files_under(&tree),
    ),
    (
      true,
      false,
      file_map(&[
        (".gitignore", "target/\n"),
        ("a.txt", "a0"),
        ("b.txt", "b0"),
        ("c.txt", "c0"),
      ])
    )
  );
  (sessions, root)
}

fn handback_request() -> RlmChildHandbackRequest {
  RlmChildHandbackRequest {
    session_id: CHILD_SESSION.to_owned(),
    rlm_child_id: "sub-0192a000".to_owned(),
    units: vec!["a.txt".to_owned(), "b.txt".to_owned(), "c.txt".to_owned()],
    scope: vec![true, true, true],
  }
}

fn timeless(run: CheckRun) -> CheckRun {
  match run {
    CheckRun::None => CheckRun::None,
    CheckRun::Pending => CheckRun::Pending,
    CheckRun::NotRun { error } => CheckRun::NotRun { error },
    CheckRun::Ran {
      command,
      outcome,
      output,
      duration_ms: _,
      workspace,
    } => CheckRun::Ran {
      command,
      outcome,
      output,
      duration_ms: 0,
      workspace,
    },
  }
}

#[tokio::test]
async fn split_spawn_projects_only_assigned_repositories_when_path_bytes_overflow(
) -> anyhow::Result<()> {
  use eukhe_types::daemon::agent_tree::{TreePlace, TreeRole};
  use std::fs;

  let agent = tempfile::tempdir()?;
  let parent = tempfile::tempdir()?;
  let base = parent.path();
  for repo in ["one", "two"] {
    fs::create_dir_all(base.join(repo).join(".git"))?;
    fs::write(base.join(repo).join("input"), repo)?;
  }
  let long = "x".repeat(220);
  let sibling = base.join("other").join(&long).join(&long).join(&long);
  fs::create_dir_all(&sibling)?;
  for i in 0..26_000 {
    fs::File::create_new(sibling.join(i.to_string()))?;
  }
  let shared = Shared::default();
  let dir = agent.path().join("agent");
  fs::create_dir_all(&dir)?;
  let sessions = host(&shared, &dir).await;
  sessions.set_identity(ParentIdentity {
    model: Some("mock/mock-1".to_owned()),
    cwd: Some(base.to_string_lossy().into_owned()),
    session_id: Some("parent-session".to_owned()),
    ..ParentIdentity::with_default_depth()
  });
  let mut request = spawn_request();
  request.workspace = WorkspaceMode::Isolated;
  request.tree = Some(TreePlace {
    role: TreeRole::Left,
    scope: vec!["one/input".to_owned(), "two/new".to_owned()],
    path: "L".to_owned(),
    deadline: None,
  });
  sessions.spawn(request).await?;
  let commands = commands_of(&shared, "create");
  let [create] = commands.as_slice() else {
    anyhow::bail!("expected one child")
  };
  let cwd = create["config"]["cwd"]
    .as_str()
    .ok_or_else(|| anyhow::anyhow!("missing child cwd"))?;
  let tree = Path::new(cwd);
  assert!(tree.join(".jj").is_dir());
  assert!(!tree.join("other").exists());
  assert_eq!(fs::read(tree.join("two/input"))?, b"two");
  fs::write(tree.join("one/input"), "child")?;
  assert_eq!(fs::read(base.join("one/input"))?, b"one");
  Ok(())
}

#[tokio::test]
async fn an_isolated_child_works_on_a_copy_handed_back_at_its_end() {
  let dir = tempfile::tempdir().unwrap();
  let parent = tempfile::tempdir().unwrap();
  let (sessions, root) = spawn_isolated(&dir.path().join("agent"), parent.path()).await;
  let tree = root.join("tree");
  std::fs::write(tree.join("a.txt"), "a-child").unwrap();
  std::fs::write(tree.join("c.txt"), "c-child").unwrap();
  std::fs::write(parent.path().join("b.txt"), "b-parent").unwrap();
  std::fs::write(parent.path().join("c.txt"), "c-parent").unwrap();
  let handback = sessions.hand_back(handback_request()).await.unwrap();
  let conflicts = root.join("conflicts");
  assert_eq!(
    handback,
    Some(ScopedHandback {
      taken: vec!["a.txt".to_owned()],
      outside: Vec::new(),
      conflicts: vec!["c.txt".to_owned()],
      kept: Some(conflicts.to_string_lossy().into_owned()),
      patch: vec![Some(1), None, Some(1)],
    })
  );
  assert_eq!(
    sessions.hand_back(handback_request()).await.unwrap(),
    handback
  );
  assert_eq!(
    files_under(parent.path()),
    file_map(&[
      (".gitignore", "target/\n"),
      ("a.txt", "a-child"),
      ("b.txt", "b-parent"),
      ("c.txt", "c-parent"),
      ("target/x", "build output"),
    ])
  );
  assert_eq!(files_under(&conflicts), file_map(&[("c.txt", "c-child")]));
  assert_eq!(
    sessions
      .hand_back(RlmChildHandbackRequest {
        session_id: "shared-child".to_owned(),
        rlm_child_id: "sub-shared".to_owned(),
        ..handback_request()
      })
      .await
      .unwrap(),
    None
  );
}

#[tokio::test]
async fn a_hand_back_integrates_before_its_checks_run() {
  let dir = tempfile::tempdir().unwrap();
  let parent = tempfile::tempdir().unwrap();
  let agent_dir = dir.path().join("agent");
  let (sessions, root) = spawn_isolated(&agent_dir, parent.path()).await;
  std::fs::write(
    agent_dir.join("config.cfg"),
    "set agentTree.checkCommand \"cat a.txt\"\n",
  )
  .unwrap();
  let tree = root.join("tree");
  std::fs::write(tree.join("a.txt"), "a-child").unwrap();
  let handback = sessions.hand_back(handback_request()).await.unwrap();
  let integrated = (
    files_under(parent.path()).get("a.txt").cloned(),
    tree.is_symlink(),
  );
  let (progress, mut heard) = tokio::sync::broadcast::channel(16);
  let checks = sessions
    .check(RlmChildCheckRequest {
      handback: handback_request(),
      progress,
    })
    .await
    .unwrap();
  let mut reports = Vec::new();
  while let Ok(report) = heard.try_recv() {
    reports.push((
      report.place,
      matches!(report.phase, CheckPhase::Ended { .. }),
    ));
  }
  let passed = CheckRun::Ran {
    command: "cat a.txt".to_owned(),
    outcome: CheckOutcome::Passed,
    output: "a-child".to_owned(),
    duration_ms: 0,
    workspace: WorkspaceDrift::Held,
  };
  assert_eq!(
    (
      handback.map(|handback| handback.taken),
      integrated,
      checks.map(|checks| (timeless(checks.child_check), timeless(checks.parent_check))),
      reports,
      std::fs::read_link(&tree).ok(),
    ),
    (
      Some(vec!["a.txt".to_owned()]),
      (Some("a-child".to_owned()), false),
      Some((passed.clone(), passed)),
      vec![
        (CheckPlace::Checkout, false),
        (CheckPlace::Checkout, true),
        (CheckPlace::Integration, false),
        (CheckPlace::Integration, true),
      ],
      Some(parent.path().to_path_buf()),
    )
  );
}

#[tokio::test]
async fn deleting_an_isolated_child_leaves_its_workspace_for_the_hand_back() {
  let dir = tempfile::tempdir().unwrap();
  let parent = tempfile::tempdir().unwrap();
  let (sessions, root) = spawn_isolated(&dir.path().join("agent"), parent.path()).await;
  std::fs::write(root.join("tree").join("a.txt"), "a-child").unwrap();
  sessions
    .delete(RlmChildDeleteRequest {
      idempotency_key: "rlm:7:delete".to_owned(),
      session_id: CHILD_SESSION.to_owned(),
      rlm_child_id: "sub-0192a000".to_owned(),
    })
    .await
    .unwrap();
  let untouched = files_under(parent.path());
  let handback = sessions.hand_back(handback_request()).await.unwrap();
  assert_eq!(
    (untouched, handback, files_under(parent.path())),
    (
      file_map(&[
        (".gitignore", "target/\n"),
        ("a.txt", "a0"),
        ("b.txt", "b0"),
        ("c.txt", "c0"),
        ("target/x", "build output"),
      ]),
      Some(ScopedHandback {
        taken: vec!["a.txt".to_owned()],
        outside: Vec::new(),
        conflicts: Vec::new(),
        kept: None,
        patch: vec![Some(1), None, None],
      }),
      file_map(&[
        (".gitignore", "target/\n"),
        ("a.txt", "a-child"),
        ("b.txt", "b0"),
        ("c.txt", "c0"),
        ("target/x", "build output"),
      ]),
    )
  );
}

#[tokio::test]
async fn a_workspace_in_the_agent_dir_moves_to_the_work_root() {
  let dir = tempfile::tempdir().unwrap();
  let parent = tempfile::tempdir().unwrap();
  let agent_dir = dir.path().join("agent");
  let (sessions, root) = spawn_isolated(&agent_dir, parent.path()).await;
  let old = agent_dir.join("workspaces/parent-session/sub-0192a000");
  std::fs::create_dir_all(old.parent().unwrap()).unwrap();
  std::fs::rename(&root, &old).unwrap();
  std::fs::write(old.join("tree/a.txt"), "a-child").unwrap();
  let handback = sessions.hand_back(handback_request()).await.unwrap();
  assert_eq!(
    (
      handback,
      files_under(parent.path()),
      std::fs::read_link(&old).ok()
    ),
    (
      Some(ScopedHandback {
        taken: vec!["a.txt".to_owned()],
        outside: Vec::new(),
        conflicts: Vec::new(),
        kept: None,
        patch: vec![Some(1), None, None],
      }),
      file_map(&[
        (".gitignore", "target/\n"),
        ("a.txt", "a-child"),
        ("b.txt", "b0"),
        ("c.txt", "c0"),
        ("target/x", "build output"),
      ]),
      Some(root),
    )
  );
}

#[tokio::test]
async fn a_workspace_move_cut_before_its_link_ends_on_next_use() {
  let dir = tempfile::tempdir().unwrap();
  let parent = tempfile::tempdir().unwrap();
  let agent_dir = dir.path().join("agent");
  let (sessions, root) = spawn_isolated(&agent_dir, parent.path()).await;
  let old = agent_dir.join("workspaces/parent-session/sub-0192a000");
  std::fs::create_dir_all(old.parent().unwrap()).unwrap();
  std::os::unix::fs::symlink(&root, old.with_file_name("sub-0192a000.link")).unwrap();
  let handback = sessions.hand_back(handback_request()).await.unwrap();
  assert_eq!(
    (
      handback,
      std::fs::read_link(&old).ok(),
      old.with_file_name("sub-0192a000.link").exists(),
    ),
    (
      Some(ScopedHandback {
        taken: Vec::new(),
        outside: Vec::new(),
        conflicts: Vec::new(),
        kept: None,
        patch: vec![None, None, None],
      }),
      Some::<PathBuf>(root),
      false
    )
  );
}
