use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::sync::PoisonError;

use eukhe_bend::rules::agent_tree::Patch;
use eukhe_bend::rules::owner::{self, SpawnAction};
use eukhe_core::orchestration::agent_messaging::{
  create_agent_session_message_row, AgentFamilyRelationship, AgentSessionMessageRowPayload,
};
use eukhe_core::orchestration::child_workspace::{
  run_check, unit_patch, CheckReport, CheckRun, ChildWorkspace, ScopedHandback, WorkspaceMode,
};
use eukhe_core::orchestration::children as durable;
use eukhe_types::daemon::agent_tree::{CheckPlace, CheckProgress};
use eukhe_types::daemon::{DaemonCommand, PromptInput, StreamingBehavior, WorkerLiveness};
use eukhe_types::input_origin::ChildFailure;
use eukhe_types::pi_ai::{Usage, UsageCost};
use tokio::sync::MutexGuard;

use super::first_prompt::{Cohort, FirstPromptGate, LeaderRead, Turn};
use super::RLM_CANCEL;
use super::{
  assert_thinking_supported, json, now_ms, resolve_child_model_from_settings, Arc, Context,
  Duration, Map, Path, Result, SupervisorChildSessions, SupervisorChildSessionsInner,
  UnpinnedChildModel, Value, PROMPT_TIMEOUT_MS, RENAME_TIMEOUT_MS, STATE_TIMEOUT_MS,
};
use crate::timeouts;
use crate::worker::Worker;

async fn resolve_child_model_allowlisted(
  this: &SupervisorChildSessionsInner,
  reference: Option<&str>,
  target: &'static str,
  unpinned: UnpinnedChildModel,
) -> Result<String> {
  let identity = this.identity.lock().expect("identity lock").clone();
  let cwd = identity.working_dir()?.to_owned();
  let agent_dir = this.agent_dir.clone();
  let reference = reference.map(str::to_string);
  tokio::task::spawn_blocking(move || {
    resolve_child_model_from_settings(
      Path::new(&cwd),
      &agent_dir,
      reference.as_deref(),
      identity.model.as_deref(),
      target,
      unpinned,
    )
  })
  .await
  .context("the child model resolution task join failed")?
}

const UNKNOWN_SESSION: &str = "Unknown active session:";

fn unknown_session(error: &anyhow::Error) -> bool {
  format!("{error:#}").starts_with(UNKNOWN_SESSION)
}

fn kill_child(selector: &str, rest: Map<String, Value>) -> DaemonCommand {
  DaemonCommand::Kill {
    id: None,
    active_session_id: selector.to_owned(),
    rest,
  }
}

fn handback_claim_owner(this: &SupervisorChildSessionsInner) -> String {
  this
    .identity
    .lock()
    .unwrap_or_else(PoisonError::into_inner)
    .session_id
    .clone()
    .unwrap_or_else(|| "child hand-back".to_owned())
}

const NOT_OWN_FAMILY: &str =
  "rlm.rename can only rename the current session or one of its direct children";

const INTERRUPTED_ERROR: &str =
  "RLM child run was interrupted: the child stopped mid-run while its parent session was down";

const WORKER_EXITED_ERROR: &str = "Child worker exited: no live worker process hosts the child";

const SUPERVISOR_RETRY_BASE: Duration = Duration::from_millis(100);
const SUPERVISOR_RETRY_MAX: Duration = Duration::from_secs(2);

async fn display_running(child_dir: &Path, child_id: &str) -> Result<bool> {
  let child_dir = child_dir.to_path_buf();
  let child_id = child_id.to_owned();
  let display = tokio::task::spawn_blocking(move || {
    super::lifecycle::running_display(&child_dir, &child_id).is_some()
  })
  .await?;
  Ok(display)
}

#[derive(Default)]
pub(super) struct DurableCalls {
  spawned: HashMap<String, durable::RlmChildSession>,
  done: HashSet<String>,
  seen_running: HashSet<String>,
  cohorts: HashMap<String, Cohort>,
  first_prompts: FirstPromptGate,
}

impl SupervisorChildSessionsInner {
  fn durable_calls(&self) -> std::sync::MutexGuard<'_, DurableCalls> {
    self
      .durable_calls
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
  }

  async fn admit_probe(
    &self,
    probe: impl Future<Output = Result<durable::RlmChildObservation>>,
  ) -> Result<durable::RlmChildObservation> {
    let observed = probe.await;
    let _admission = self.watch_gate.lock().await;
    observed
  }

  async fn refresh_parent_model(&self) {
    let source = self
      .parent_model
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .clone();
    let Some(source) = source else {
      return;
    };
    if let Some(model) = source().await {
      self
        .identity
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .model = Some(model);
    }
  }

  fn durable_selector(&self, session_id: &str) -> String {
    self.durable_calls().spawned.get(session_id).map_or_else(
      || session_id.to_owned(),
      |child| child.active_session_id.clone(),
    )
  }

  async fn durable_command(
    &self,
    session_id: &str,
    timeout_ms: u64,
    make: impl Fn(&str) -> DaemonCommand,
  ) -> Result<Value> {
    let selector = self.durable_selector(session_id);
    match self.command(&make(&selector), timeout_ms).await {
      Err(error) if selector != session_id && unknown_session(&error) => {
        self.command(&make(session_id), timeout_ms).await
      }
      other => other,
    }
  }

  async fn end_child(&self, session_id: &str, make: impl Fn(&str) -> DaemonCommand) -> Result<()> {
    match self
      .durable_command(
        session_id,
        timeouts::derived().rlm_child_kill_timeout_ms,
        make,
      )
      .await
    {
      Err(error) if !unknown_session(&error) => Err(error),
      Ok(_) | Err(_) => Ok(()),
    }
  }

  fn child_workspace(&self, child_id: &str) -> Result<ChildWorkspace> {
    let identity = self.identity.lock().unwrap_or_else(PoisonError::into_inner);
    self
      .workspace_root(child_id, &identity)
      .map(ChildWorkspace::at)
  }

  fn created_child_workspace(&self, child_id: &str) -> Result<Option<ChildWorkspace>> {
    let workspace = self.child_workspace(child_id)?;
    Ok(workspace.is_created().then_some(workspace))
  }

  async fn keyed_child_command(
    &self,
    request: durable::RlmChildCancelRequest,
    verb: &str,
    make: impl Fn(&str) -> DaemonCommand,
  ) -> Result<()> {
    if self.durable_calls().done.contains(&request.idempotency_key) {
      return Ok(());
    }
    self
      .end_child(&request.session_id, make)
      .await
      .with_context(|| format!("{verb} RLM child session {}", request.session_id))?;
    self.durable_calls().done.insert(request.idempotency_key);
    Ok(())
  }

  async fn resident_child(&self, session_id: &str) -> Result<Option<Value>> {
    let listed = self
      .command(
        &DaemonCommand::List {
          id: None,
          all: Some(true),
          cwd: None,
          session_dir: None,
          include_client_owned: Some(true),
          rest: Map::default(),
        },
        STATE_TIMEOUT_MS,
      )
      .await?;
    let sessions = listed
      .get("sessions")
      .and_then(Value::as_array)
      .or_else(|| listed.as_array());
    Ok(sessions.and_then(|sessions| {
      sessions
        .iter()
        .find(|summary| summary.get("sessionId").and_then(Value::as_str) == Some(session_id))
        .cloned()
    }))
  }

  async fn child_usage(&self, session_id: &str) -> Result<Option<Usage>> {
    let stats = self
      .durable_command(session_id, STATE_TIMEOUT_MS, |selector| {
        DaemonCommand::GetSessionStats {
          id: None,
          active_session_id: selector.to_owned(),
          rest: Map::default(),
        }
      })
      .await?;
    Ok(stats_usage(&stats))
  }

  async fn leader_read(&self, session_id: &str, ticket: Option<&Value>) -> Result<LeaderRead> {
    let busy = if let Some(ticket) = ticket {
      let state = self
        .durable_command(session_id, STATE_TIMEOUT_MS, |selector| {
          DaemonCommand::GetState {
            id: None,
            active_session_id: selector.to_owned(),
            rest: Map::from_iter([(Worker::FIRST_PROMPT.to_owned(), ticket.clone())]),
          }
        })
        .await?;
      if state[Worker::FIRST_PROMPT] == true {
        return Ok(LeaderRead::Done);
      }
      state["busy"]
        .as_bool()
        .context("missing first prompt activity")?
    } else {
      self.child_busy(&self.durable_selector(session_id)).await?
    };
    Ok(if busy {
      LeaderRead::Running
    } else {
      LeaderRead::Idle
    })
  }

  fn kickoff(&self, request: &durable::RlmChildPromptRequest) -> (String, Value) {
    let content = format!("{}\n\n{}", request.kind.label(), request.prompt);
    let mut from = json!({ "activeSessionId": self.parent_active_session_id });
    let session_id = self
      .identity
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .session_id
      .clone();
    if let Some(session_id) = session_id {
      from["sessionId"] = json!(session_id);
    }
    let name_source = self
      .parent_name
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .clone();
    if let Some(name) = name_source.and_then(|source| source()) {
      from["sessionName"] = json!(name);
    }
    let mut row = create_agent_session_message_row(&AgentSessionMessageRowPayload {
      id: &request.row_id,
      prompt: &content,
      message: &request.prompt,
      from: &from,
      from_kin: eukhe_types::input_origin::Kin::Parent,
      target: None,
      timestamp: now_ms(),
    });
    if let Some(details) = row.get_mut("details").and_then(Value::as_object_mut) {
      details.insert("deliveryKind".to_owned(), json!(request.kind.as_str()));
      if let Some(more) = &request.details {
        details.extend(more.clone());
      }
    }
    (content, row)
  }
}

pub(super) fn stats_usage(stats: &Value) -> Option<Usage> {
  let tokens = stats.get("tokens")?;
  let count = |key: &str| tokens.get(key).and_then(Value::as_u64).unwrap_or(0);
  let usage = Usage {
    input: count("input"),
    output: count("output"),
    cache_read: count("cacheRead"),
    cache_write: count("cacheWrite"),
    cache_write_1h: None,
    reasoning: None,
    total_tokens: count("total"),
    cost: UsageCost {
      total: stats.get("cost").and_then(Value::as_f64).unwrap_or(0.0),
      ..UsageCost::default()
    },
  };
  (usage != Usage::default()).then_some(usage)
}

fn summary_str(summary: &Value, key: &str) -> Option<String> {
  summary
    .get(key)
    .and_then(Value::as_str)
    .filter(|value| !value.is_empty())
    .map(str::to_owned)
}

impl durable::RlmSubagentHost for SupervisorChildSessions {
  fn spawn(
    &self,
    request: durable::RlmChildSpawnRequest,
  ) -> durable::RlmHostFuture<'_, durable::RlmChildSession> {
    let this = Arc::clone(&self.inner);
    Box::pin(async move {
      let session_id = request.child.session_id.clone();
      if let Some(child) = this.durable_calls().spawned.get(&session_id) {
        return Ok(child.clone());
      }
      let done = this.durable_calls().done.contains(&request.idempotency_key);
      this.refresh_parent_model().await;
      let unpinned = if request.worker {
        UnpinnedChildModel::Parent
      } else {
        UnpinnedChildModel::SubagentDefault
      };
      let model =
        resolve_child_model_allowlisted(&this, request.model.as_deref(), "subagent", unpinned)
          .await?;
      assert_thinking_supported(&this.agent_dir, request.thinking.as_deref(), &model)?;
      let identity = this.identity.lock().expect("identity lock").clone();
      let child_dir = this.child_session_dir(&request.child.rlm_child_id, &identity)?;
      let saved_dir = child_dir.join(&session_id);
      let existing_path = crate::worker::durable_host::session_exists(&saved_dir)?;
      let resident = this.resident_child(&session_id).await?;
      let spawn_action = owner::spawn(owner::SpawnFacts {
        spawned: owner::Flag::No,
        done: owner::Flag::of(done),
        resident: owner::Flag::of(resident.is_some()),
        saved: owner::Flag::of(existing_path),
      })?;
      let open_saved = matches!(spawn_action, SpawnAction::OpenSaved);
      let endpoint = match spawn_action {
        SpawnAction::Reject => {
          anyhow::bail!("RLM child spawn was already completed without its session");
        }
        SpawnAction::Reuse => {
          let summary = resident.ok_or_else(|| {
            anyhow::anyhow!("the compiled spawn core reused a child that is not resident")
          })?;
          super::lifecycle::CreatedChild {
            active_session_id: summary_str(&summary, "activeSessionId")
              .unwrap_or_else(|| session_id.clone()),
            session_name: summary_str(&summary, "sessionName"),
          }
        }
        SpawnAction::OpenSaved | SpawnAction::Create => {
          let parent_cwd = identity.working_dir()?.to_owned();
          let cwd = match request.workspace {
            WorkspaceMode::Shared => parent_cwd,
            WorkspaceMode::Isolated => {
              let scope = request
                .tree
                .as_ref()
                .map_or(&[][..], |place| place.scope.as_slice());
              let workspace =
                ChildWorkspace::at(this.workspace_root(&request.child.rlm_child_id, &identity)?)
                  .with_copy_scope(scope);
              let work_root = eukhe_platform::dirs::work_root_of(&this.agent_dir);
              let state: Vec<&Path> = [Some(this.agent_dir.as_path()), work_root.as_deref()]
                .into_iter()
                .flatten()
                .collect();
              workspace
                .create(Path::new(&parent_cwd), &state)
                .await
                .context("cannot create the child's isolated workspace")?;
              workspace.tree().to_string_lossy().into_owned()
            }
          };
          let created = match this
            .create_child(
              &request,
              &identity,
              &model,
              &cwd,
              &child_dir,
              open_saved.then_some(saved_dir.as_path()),
            )
            .await
          {
            Ok(created) => created,
            Err(error) => {
              if crate::worker::durable_host::session_exists(&saved_dir)? {
                super::lifecycle::CreatedChild {
                  active_session_id: session_id.clone(),
                  session_name: Some(request.name.clone()),
                }
              } else {
                return Err(error);
              }
            }
          };
          this.durable_calls().cohorts.insert(
            session_id.clone(),
            Cohort {
              model: model.clone(),
              cwd,
            },
          );
          created
        }
      };
      let child = durable::RlmChildSession {
        active_session_id: endpoint.active_session_id,
        session_id: session_id.clone(),
        session_name: endpoint.session_name.unwrap_or(request.name),
        session_dir: child_dir.to_string_lossy().into_owned(),
        model,
      };
      this
        .durable_calls()
        .spawned
        .insert(session_id, child.clone());
      this.durable_calls().done.insert(request.idempotency_key);
      Ok(child)
    })
  }

  fn prompt(&self, request: durable::RlmChildPromptRequest) -> durable::RlmHostFuture<'_, ()> {
    let this = Arc::clone(&self.inner);
    Box::pin(async move {
      if this.durable_calls().done.contains(&request.idempotency_key) {
        return Ok(());
      }
      let key = request.idempotency_key.clone();
      let (content, kickoff) = this.kickoff(&request);
      let deadline = tokio::time::Instant::now() + Duration::from_millis(PROMPT_TIMEOUT_MS);
      let turn = {
        let mut calls = this.durable_calls();
        if let Some(cohort) = calls.cohorts.remove(&request.session_id) {
          calls.first_prompts.turn(cohort)
        } else {
          Turn::Open
        }
      };
      let leader = match turn {
        Turn::Lead(leader) => Some(leader),
        Turn::Follow(follower) => {
          follower.wait(deadline).await;
          None
        }
        Turn::Open => None,
      };
      let make = |selector: &str| DaemonCommand::Prompt {
        id: None,
        active_session_id: selector.to_owned(),
        message: content.clone(),
        input: PromptInput {
          content: None,
          images: (!request.images.is_empty()).then(|| json!(request.images)),
          streaming_behavior: request.kind.steers().then_some(StreamingBehavior::Steer),
          queue_if_busy: None,
          expand_prompt_templates: None,
          source: Some(json!("rpc")),
          agent_message_id: None,
          custom_message: Some(kickoff.clone()),
          queue_key: None,
          prefix_messages: None,
          admission_id: Some(key.clone()),
          rlm_notice_nonce: None,
          reply_to: None,
        },
        rest: if leader.is_some() {
          Map::from_iter([(Worker::FIRST_PROMPT.to_owned(), json!(request.session_id))])
        } else {
          Map::default()
        },
      };
      let mut pause = SUPERVISOR_RETRY_BASE;
      let response = loop {
        match this
          .durable_command(&request.session_id, PROMPT_TIMEOUT_MS, &make)
          .await
        {
          Err(error)
            if crate::supervisor_link::supervisor_unreachable(&error)
              && tokio::time::Instant::now() + pause < deadline =>
          {
            tokio::time::sleep(pause).await;
            pause = (pause * 2).min(SUPERVISOR_RETRY_MAX);
          }
          outcome => {
            break outcome.map_err(|error| {
              error.context(format!("prompt RLM child session {}", request.session_id))
            })?;
          }
        }
      };
      this.durable_calls().done.insert(key);
      if let Some(leader) = leader {
        tokio::spawn(async move {
          let ticket = response.get(Worker::FIRST_PROMPT);
          leader
            .watch(|| async {
              match this.leader_read(&request.session_id, ticket).await {
                Ok(read) => read,
                Err(_) => LeaderRead::Done,
              }
            })
            .await;
        });
      }
      Ok(())
    })
  }

  fn wait_settled(
    &self,
    request: durable::RlmChildWaitRequest,
  ) -> durable::RlmHostFuture<'_, durable::RlmChildObservation> {
    let this = &self.inner;
    let probe = async move {
      let selector = this.durable_selector(&request.session_id);
      let request = &request;
      let observe = move |state: durable::RlmChildOutcome| async move {
        durable::RlmChildObservation {
          state,
          usage: this.child_usage(&request.session_id).await.ok().flatten(),
        }
      };
      let seen_running = || {
        this
          .durable_calls()
          .seen_running
          .insert(request.session_id.clone());
      };
      let child_dir = {
        let identity = this.identity.lock().unwrap_or_else(PoisonError::into_inner);
        this.child_session_path(&request.rlm_child_id, &identity)
      };
      let (spawned, resumed) = {
        let calls = this.durable_calls();
        let spawned = calls.spawned.contains_key(&request.session_id);
        (
          spawned,
          !spawned && !calls.seen_running.contains(&request.session_id),
        )
      };
      let interrupted = || durable::RlmChildOutcome::Failed {
        failure: ChildFailure::Interrupted,
        error: INTERRUPTED_ERROR.to_owned(),
        progress: None,
        paused: false,
        acceptance: None,
        items: None,
      };
      let observed: Result<durable::RlmChildObservation> = async {
        let mut unsettled_resume =
          resumed && display_running(&child_dir, &request.rlm_child_id).await?;
        if unsettled_resume {
          match this.child_busy(&selector).await {
            Ok(true) => {
              seen_running();
              unsettled_resume = false;
            }
            Ok(false) => {}
            Err(error) if unknown_session(&error) => {
              return Ok(observe(interrupted()).await);
            }
            Err(error) => return Err(error),
          }
        }
        let outcome = this.observe_child(&selector, request, spawned).await?;
        let outcome = match outcome {
          state @ (durable::RlmChildOutcome::Running { .. }
          | durable::RlmChildOutcome::Idle { .. }) => {
            seen_running();
            state
          }
          state @ durable::RlmChildOutcome::Failed { .. } => state,
          durable::RlmChildOutcome::Answered { .. } if unsettled_resume => {
            return Ok(observe(interrupted()).await);
          }
          state @ durable::RlmChildOutcome::Answered { .. } => {
            super::lifecycle::complete_child_display(
              child_dir.clone(),
              request.rlm_child_id.clone(),
            )
            .await;
            state
          }
        };
        Ok(observe(outcome).await)
      }
      .await;
      let probe_error = match observed {
        Ok(observation) => return Ok(observation),
        Err(error) => error,
      };
      let liveness = this
        .command(
          &DaemonCommand::GetWorkerLiveness {
            id: None,
            active_session_id: selector.clone(),
            rest: Map::default(),
          },
          STATE_TIMEOUT_MS,
        )
        .await
        .and_then(|data| {
          serde_json::from_value::<WorkerLiveness>(data["liveness"].clone())
            .context("invalid worker liveness verdict")
        })
        .with_context(|| format!("RLM child probe failed: {probe_error:#}"))?;
      match liveness {
        WorkerLiveness::Live | WorkerLiveness::Recovering => {
          Err(probe_error.context(format!("RLM child worker is {liveness:?}")))
        }
        WorkerLiveness::Gone => Ok(
          observe(durable::RlmChildOutcome::Failed {
            failure: ChildFailure::WorkerExited,
            error: WORKER_EXITED_ERROR.to_owned(),
            progress: None,
            paused: false,
            acceptance: None,
            items: None,
          })
          .await,
        ),
      }
    };
    Box::pin(this.admit_probe(probe))
  }

  fn cancel(&self, request: durable::RlmChildCancelRequest) -> durable::RlmHostFuture<'_, ()> {
    let this = Arc::clone(&self.inner);
    Box::pin(async move {
      this
        .keyed_child_command(request, "cancel", |selector| DaemonCommand::Abort {
          id: None,
          active_session_id: selector.to_owned(),
          rest: Map::from_iter([(RLM_CANCEL.to_owned(), Value::Bool(true))]),
        })
        .await
    })
  }

  fn stop(&self, request: durable::RlmChildCancelRequest) -> durable::RlmHostFuture<'_, ()> {
    let this = Arc::clone(&self.inner);
    Box::pin(async move {
      this
        .keyed_child_command(request, "stop", |selector| kill_child(selector, Map::new()))
        .await
    })
  }

  fn pause(&self, request: durable::RlmChildPauseRequest) -> durable::RlmHostFuture<'_, ()> {
    let this = Arc::clone(&self.inner);
    Box::pin(async move {
      this
        .durable_command(
          &request.session_id,
          STATE_TIMEOUT_MS,
          |selector| match request.action {
            durable::PauseAction::Pause => DaemonCommand::PauseWorkers {
              id: None,
              active_session_id: selector.to_owned(),
              own_run: Some(true),
              rest: Map::default(),
            },
            durable::PauseAction::Resume => DaemonCommand::ResumeWorkers {
              id: None,
              active_session_id: selector.to_owned(),
              own_run: Some(true),
              rest: Map::default(),
            },
          },
        )
        .await
        .map(drop)
        .with_context(|| format!("pause or resume RLM child {}", request.session_id))
    })
  }

  fn session_command(
    &self,
    request: durable::RlmChildCommandRequest,
  ) -> durable::RlmHostFuture<'_, ()> {
    let this = Arc::clone(&self.inner);
    Box::pin(async move {
      this
        .durable_command(&request.session_id, PROMPT_TIMEOUT_MS, |selector| {
          DaemonCommand::Prompt {
            id: None,
            active_session_id: selector.to_owned(),
            message: request.text.clone(),
            input: PromptInput {
              content: None,
              images: None,
              streaming_behavior: None,
              queue_if_busy: None,
              expand_prompt_templates: None,
              source: Some(json!("rpc")),
              agent_message_id: None,
              custom_message: None,
              queue_key: None,
              prefix_messages: None,
              admission_id: None,
              rlm_notice_nonce: None,
              reply_to: None,
            },
            rest: Map::default(),
          }
        })
        .await
        .map(drop)
        .with_context(|| format!("run {} on RLM child {}", request.text, request.session_id))
    })
  }

  fn delete(&self, request: durable::RlmChildDeleteRequest) -> durable::RlmHostFuture<'_, ()> {
    let this = Arc::clone(&self.inner);
    Box::pin(async move {
      if this.durable_calls().done.contains(&request.idempotency_key) {
        return Ok(());
      }
      this
        .end_child(&request.session_id, |selector| {
          kill_child(
            selector,
            Map::from_iter([
              ("rlmLedgerDelete".to_owned(), json!("user")),
              ("rlmChildId".to_owned(), json!(request.rlm_child_id)),
            ]),
          )
        })
        .await?;
      {
        let mut calls = this.durable_calls();
        calls.done.insert(request.idempotency_key);
        calls.spawned.remove(&request.session_id);
      }
      let notifier = this
        .delete_notifier
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone();
      if let Some(notify) = notifier {
        notify(&request.rlm_child_id);
      }
      Ok(())
    })
  }

  fn list(&self) -> durable::RlmHostFuture<'_, Vec<durable::RlmChildListing>> {
    let this = Arc::clone(&self.inner);
    Box::pin(async move {
      let children: Vec<String> = this.durable_calls().spawned.keys().cloned().collect();
      let mut listings = Vec::with_capacity(children.len());
      for session_id in children {
        let selector = this.durable_selector(&session_id);
        let facts = this.child_facts(&selector).await.ok();
        let activity = facts.as_ref().map(|facts| {
          if facts.busy {
            durable::RlmChildActivityKind::Executing
          } else {
            durable::RlmChildActivityKind::Waiting
          }
        });
        listings.push(durable::RlmChildListing {
          session_id,
          activity,
          tool_name: None,
          tool_use_count: None,
          progress_note: None,
          last_activity_at: None,
          paused: facts.is_some_and(|facts| facts.paused),
        });
      }
      Ok(listings)
    })
  }

  fn rename(&self, request: durable::RlmRenameRequest) -> durable::RlmHostFuture<'_, ()> {
    let this = Arc::clone(&self.inner);
    Box::pin(async move {
      let rename = |selector: &str, renamed_by: Option<&str>| DaemonCommand::Rename {
        id: None,
        active_session_id: selector.to_owned(),
        name: request.name.clone(),
        renamed_by: renamed_by.map(str::to_owned),
        rest: Map::default(),
      };
      match &request.target {
        durable::RlmRenameTarget::Session { selector } => {
          if let Some(selector) = selector {
            let own_session_id = this
              .identity
              .lock()
              .unwrap_or_else(PoisonError::into_inner)
              .session_id
              .clone();
            if *selector != this.parent_active_session_id
              && own_session_id.as_deref() != Some(selector.as_str())
            {
              anyhow::bail!("{NOT_OWN_FAMILY}");
            }
          }
          let own = this.parent_active_session_id.clone();
          this
            .command(&rename(&own, None), RENAME_TIMEOUT_MS)
            .await
            .map_err(|error| error.context(format!("rename session \"{own}\"")))?;
        }
        durable::RlmRenameTarget::Child { session_id } => {
          let parent = AgentFamilyRelationship::Parent.as_str();
          this
            .durable_command(session_id, RENAME_TIMEOUT_MS, |selector| {
              rename(selector, Some(parent))
            })
            .await
            .map_err(|error| error.context(format!("rename RLM child session {session_id}")))?;
        }
      }
      Ok(())
    })
  }

  fn hand_back(
    &self,
    request: durable::RlmChildHandbackRequest,
  ) -> durable::RlmHostFuture<'_, Option<ScopedHandback>> {
    let this = Arc::clone(&self.inner);
    Box::pin(async move {
      let Some(workspace) = this.created_child_workspace(&request.rlm_child_id)? else {
        return Ok(None);
      };
      if !workspace.is_handed_back() {
        this
          .end_child(&request.session_id, |selector| {
            kill_child(selector, Map::new())
          })
          .await
          .with_context(|| {
            format!(
              "stop RLM child session {} before its hand-back",
              request.session_id
            )
          })?;
      }
      let handback = workspace
        .hand_back_scoped_for(
          &this.agent_dir,
          &handback_claim_owner(&this),
          &request.units,
          &request.scope,
        )
        .await
        .with_context(|| {
          format!(
            "hand back RLM child {}'s workspace (session {})",
            request.rlm_child_id, request.session_id
          )
        })?;
      Ok(Some(handback))
    })
  }

  fn check(
    &self,
    request: durable::RlmChildCheckRequest,
  ) -> durable::RlmHostFuture<'_, Option<durable::HandbackChecks>> {
    let this = Arc::clone(&self.inner);
    Box::pin(async move {
      let durable::RlmChildCheckRequest {
        handback: request,
        progress,
      } = request;
      let Some(workspace) = this.created_child_workspace(&request.rlm_child_id)? else {
        return Ok(None);
      };
      let parent_cwd = this
        .identity
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .working_dir()?
        .to_owned();
      let agent_dir = this.agent_dir.clone();
      let cwd = parent_cwd.clone();
      let config = tokio::task::spawn_blocking(move || {
        eukhe_core::resources::settings::SettingsManager::create(Path::new(&cwd), &agent_dir)
          .get_agent_tree_check()
      })
      .await
      .context("the agent tree check settings read task join failed")?;
      let report = |place| {
        let (child, progress) = (request.rlm_child_id.clone(), progress.clone());
        move |report: CheckReport| {
          let _heard = progress.send(CheckProgress {
            child: child.clone(),
            place,
            command: report.command,
            elapsed_ms: report.elapsed_ms,
            phase: report.phase,
          });
        }
      };
      let handback = workspace
        .hand_back_scoped_for(
          &this.agent_dir,
          &handback_claim_owner(&this),
          &request.units,
          &request.scope,
        )
        .await
        .with_context(|| {
          format!(
            "read RLM child {}'s hand-back (session {})",
            request.rlm_child_id, request.session_id
          )
        })?;
      let child_check = if workspace.has_copies() {
        let changed = workspace.changed().await?;
        run_check(
          &workspace.tree(),
          &changed,
          &config,
          &report(CheckPlace::Checkout),
        )
        .await
      } else {
        CheckRun::None
      };
      let taken: Vec<std::path::PathBuf> = handback
        .taken
        .iter()
        .map(std::path::PathBuf::from)
        .collect();
      let parent_check = run_check(
        Path::new(&parent_cwd),
        &taken,
        &config,
        &report(CheckPlace::Integration),
      )
      .await;
      workspace.close().await.with_context(|| {
        format!(
          "close RLM child {}'s checkout (session {})",
          request.rlm_child_id, request.session_id
        )
      })?;
      Ok(Some(durable::HandbackChecks {
        child_check,
        parent_check,
      }))
    })
  }

  fn close(&self, request: durable::RlmChildHandbackRequest) -> durable::RlmHostFuture<'_, ()> {
    let this = Arc::clone(&self.inner);
    Box::pin(async move {
      let workspace = this.child_workspace(&request.rlm_child_id)?;
      if !workspace.is_handed_back() {
        return Ok(());
      }
      workspace.close().await.with_context(|| {
        format!(
          "close RLM child {}'s checkout (session {})",
          request.rlm_child_id, request.session_id
        )
      })
    })
  }

  fn measure(
    &self,
    request: durable::RlmChildHandbackRequest,
  ) -> durable::RlmHostFuture<'_, Option<Patch>> {
    let this = Arc::clone(&self.inner);
    Box::pin(async move {
      let Some(workspace) = this.created_child_workspace(&request.rlm_child_id)? else {
        return Ok(None);
      };
      if workspace.is_handed_back() {
        return Ok(None);
      }
      let changed = workspace.changed().await.with_context(|| {
        format!(
          "read RLM child {}'s changes (session {})",
          request.rlm_child_id, request.session_id
        )
      })?;
      Ok(Some(unit_patch(&request.units, &changed)))
    })
  }
}

impl SupervisorChildSessions {
  async fn close_durable_children(
    &self,
    session_ids: &[String],
    reason: super::ChildCloseReason,
  ) -> Result<MutexGuard<'_, ()>> {
    let watches = self.inner.watch_gate.lock().await;
    let mut first_error = None;
    for session_id in session_ids {
      let killed = self
        .inner
        .end_child(session_id, |selector| {
          let mut rest = Map::new();
          if let Some(marker) = reason.wire_marker() {
            rest.insert("rlmCloseReason".to_owned(), json!(marker));
          }
          kill_child(selector, rest)
        })
        .await;
      match killed {
        Err(error) => {
          first_error
            .get_or_insert_with(|| error.context(format!("close RLM child session {session_id}")));
        }
        Ok(()) => {
          self.inner.durable_calls().spawned.remove(session_id);
        }
      }
    }
    first_error.map_or(Ok(watches), Err)
  }
}

impl crate::worker::HostedSession {
  /// # Errors
  pub(crate) async fn close_rlm_children(
    &self,
    reason: super::ChildCloseReason,
  ) -> Result<Option<MutexGuard<'_, ()>>> {
    let Some(host) = self.rlm_children() else {
      return Ok(None);
    };
    let main = self.main()?;
    let records = durable::list_children(
      self.harness(),
      main.id(),
      &eukhe_chord::context::BACKGROUND_CONTEXT,
    )
    .await?;
    let session_ids = records
      .into_iter()
      .filter_map(|record| record.entry.session_id)
      .collect::<Vec<_>>();
    host
      .close_durable_children(&session_ids, reason)
      .await
      .map(Some)
  }
}

#[cfg(test)]
mod tests;
