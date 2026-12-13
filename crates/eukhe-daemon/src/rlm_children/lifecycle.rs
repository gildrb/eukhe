//! The child-lifecycle concern: session creation, the busy/outcome reads
//! and the settle wait, and the spawn-admission outbox type
//! (`CreatedChild`).
use eukhe_core::durable::children as durable;

use super::{
    anyhow, json, now_ms, Context, DaemonCommand, DaemonSessionLifecycle, Duration, Map,
    ParentIdentity, Path, PathBuf, Result, SupervisorChildSessionsInner, Value, CREATE_TIMEOUT_MS,
    IDLE_WAIT_GRACE_MS, RUNTIME_METADATA_PROMPT_MAX, STATE_TIMEOUT_MS,
};

pub(super) struct CreatedChild {
    pub(super) active_session_id: String,
    pub(super) session_name: Option<String>,
}

impl CreatedChild {
    /// The created session's live id (`activeSessionId`, the supervisor
    /// rows' `id` fallback) and name, from its summary.
    fn from_summary(summary: &Value) -> Result<Self> {
        let active_session_id = summary
            .get("activeSessionId")
            .or_else(|| summary.get("id"))
            .and_then(Value::as_str)
            .filter(|id| !id.is_empty())
            .ok_or_else(|| anyhow!("supervisor returned a session summary without an id"))?;
        Ok(Self {
            active_session_id: active_session_id.to_string(),
            session_name: summary
                .get("sessionName")
                .and_then(Value::as_str)
                .map(str::to_string),
        })
    }
}

/// A child's live facts from its `get_state`.
pub(super) struct ChildFacts {
    /// Work in flight: a run, queued input, or running descendants.
    pub(super) busy: bool,
    /// Its tree is paused.
    pub(super) paused: bool,
}

impl SupervisorChildSessionsInner {
    /// Create one child session over the supervisor link (no prompt yet).
    /// A create naming an existing storage reopens it, so a passivated
    /// child is found again by the durable task's session id.
    pub(super) async fn create_child(
        &self,
        request: &durable::RlmChildSpawnRequest,
        identity: &ParentIdentity,
        model: &str,
        cwd: &str,
        session_dir: &Path,
    ) -> Result<CreatedChild> {
        let mut metadata = json!({
            "kind": "subagent",
            "rlmChildId": request.child.rlm_child_id,
            "parentActiveSessionId": self.parent_active_session_id,
            "rlmDepth": request.depth,
            "createdAt": now_ms(),
            // Main's worker: its own chat and the worker doctrine.
            "worker": request.worker,
        });
        // The child's place in the agent tree (`treeRole`, `treeScope`,
        // `treePath`, `treeAllowance`, `treeDeadline`): the child session
        // reads it back, the roster shows it.
        if let (Some(place), Some(fields)) = (&request.tree, metadata.as_object_mut()) {
            if let Value::Object(keys) = serde_json::to_value(place)? {
                fields.extend(keys);
            }
        }
        let mut config = json!({
            "cwd": cwd,
            "sessionDir": session_dir.to_string_lossy(),
            "rlmDepth": request.depth,
            "rlmMaxDepth": request.max_depth,
            "sessionId": request.child.session_id,
        });
        if let Some(session_id) = &identity.session_id {
            metadata["parentSessionId"] = json!(session_id);
        }
        if let Some(parent_file) = &identity.session_file {
            metadata["parentSessionFile"] = json!(parent_file);
        }
        if request.prompt.len() <= RUNTIME_METADATA_PROMPT_MAX {
            metadata["prompt"] = json!(request.prompt);
        }
        if let Some((provider, id)) = model.split_once('/') {
            config["provider"] = json!(provider);
            config["model"] = json!(id);
            // The supervisor's display entry carries the resolved model
            // for passive hydration.
            metadata["model"] = json!({ "provider": provider, "modelId": id });
        } else {
            config["model"] = json!(model);
        }
        if let Some(thinking) = request.thinking.as_ref().or(identity.thinking.as_ref()) {
            config["thinking"] = json!(thinking);
        }
        if let Some(parent_file) = &identity.session_file {
            config["parentSessionPath"] = json!(parent_file);
        }
        // The anchor rides the session options, never the runtime metadata.
        if let Some(request_id) = &request.spawned_by_request_id {
            config["spawnedByRequestId"] = json!(request_id);
        }
        if let Some(acceptance) = &request.acceptance {
            config["acceptance"] = serde_json::to_value(acceptance)?;
        }
        if let Some(script) = &identity.child_script {
            config["script"] = json!(script);
            // The scripted engine rides the identity down the recursion
            // (the TS child runtime inherits the parent's sessionConfig, so
            // a harness child spawns harness grandchildren the same way).
            config["childScript"] = json!(script);
        }
        // The child starts from the family its parent has now (its
        // inherited layers, under its own profile and sets).
        let family = self
            .parent_cvar_family
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        if let Some(family) = family {
            config["cvarFamily"] = serde_json::to_value(family())?;
        }
        let create = DaemonCommand::Create {
            id: None,
            session_path: None,
            continue_recent: None,
            no_session: None,
            name: Some(request.name.clone()),
            config: Some(config),
            runtime_metadata: Some(metadata),
            lifecycle: Some(DaemonSessionLifecycle::Resident),
            env: None,
            launch_env: None,
            rest: Map::default(),
        };
        let summary = self
            .command(&create, CREATE_TIMEOUT_MS)
            .await
            .with_context(|| format!("spawn RLM child session {}", request.child.rlm_child_id))?;
        CreatedChild::from_summary(&summary)
    }

    /// Whether the child worker still has work in flight (streaming,
    /// queued, or its own children still running - so a child stays
    /// running while any descendant does). `Err` means the child cannot be
    /// reached right now.
    pub(super) async fn child_busy(&self, active_session_id: &str) -> Result<bool> {
        Ok(self.child_facts(active_session_id).await?.busy)
    }

    /// The child's live facts from its `get_state`: busy (see
    /// [`Self::child_busy`]) and paused (its tree is paused). `Err` means
    /// the child cannot be reached right now.
    pub(super) async fn child_facts(&self, active_session_id: &str) -> Result<ChildFacts> {
        let command = DaemonCommand::GetState {
            id: None,
            active_session_id: active_session_id.to_string(),
            rest: Map::default(),
        };
        let state = self.command(&command, STATE_TIMEOUT_MS).await?;
        let flag = |name: &str| state.get(name).and_then(Value::as_bool).unwrap_or(false);
        Ok(ChildFacts {
            busy: flag("isStreaming")
                || flag("hasRunningSubagents")
                || state
                    .get("sessionActions")
                    .and_then(|actions| actions.get("queuedCount"))
                    .and_then(Value::as_u64)
                    .unwrap_or(0)
                    > 0,
            paused: flag("isPaused"),
        })
    }

    /// The child's run outcome (`get_run_outcome`), read from its own
    /// durable state: its run in flight, its last run's terminal, the
    /// background jobs it still owns, and its progress token. `Err` means
    /// the child cannot be reached right now.
    pub(super) async fn child_outcome(
        &self,
        active_session_id: &str,
    ) -> Result<durable::RlmChildOutcome> {
        let command = DaemonCommand::GetRunOutcome {
            id: None,
            active_session_id: active_session_id.to_string(),
            rest: Map::default(),
        };
        let outcome = self.command(&command, STATE_TIMEOUT_MS).await?;
        serde_json::from_value(outcome)
            .with_context(|| format!("read RLM child {active_session_id}'s run outcome"))
    }

    /// Best-effort bounded wait for one child, its descendants, and its
    /// background jobs to settle. The wait is a
    /// snapshot helper, not a gate: its timeout is not an error, and the
    /// caller re-reads the child's state afterwards (TS collect: "a
    /// timeout returns current snapshots, never an error").
    pub(super) async fn wait_for_child(&self, active_session_id: &str, budget: Duration) {
        if budget.is_zero() {
            return;
        }
        // The child's own descendants and background jobs keep it unsettled
        // (`child_outcome`), so the wait holds until they settle too.
        let command = DaemonCommand::WaitForIdle {
            id: None,
            active_session_id: active_session_id.to_string(),
            wait_for_rlm_quiescence: Some(true),
            rest: Map::from_iter([("waitForBackgroundJobs".to_owned(), json!(true))]),
        };
        let _ = self
            .command(&command, budget.as_millis() as u64 + IDLE_WAIT_GRACE_MS)
            .await;
    }
}

/// Both a restart probe and display completion must see a running entry
/// belonging to this child, not a stale entry in a reused directory.
pub(super) fn running_display(
    session_dir: &Path,
    child_id: &str,
) -> Option<crate::rlm_ledger::RlmSubagentDisplayEntry> {
    crate::rlm_ledger::read_rlm_subagent_display(session_dir).filter(|display| {
        display.child_id == child_id && display.status == crate::rlm_ledger::DisplayStatus::Running
    })
}

/// Complete a settled child's display entry (TS
/// `completeRlmSubagentRuntime`): `rlm-subagent.json` in the per-child
/// `session_dir` flips from `running` to `completed`, so a restarted parent
/// relists the child as completed rather than interrupted. Only a
/// successful run completes it; an entry naming another child or already
/// past `running` is left alone. Failures are logged, never the settle's.
pub(super) async fn complete_child_display(session_dir: PathBuf, child_id: String) {
    let completed = tokio::task::spawn_blocking(move || {
        let Some(mut display) = running_display(&session_dir, &child_id) else {
            return Ok(());
        };
        display.status = crate::rlm_ledger::DisplayStatus::Completed;
        crate::rlm_ledger::write_rlm_subagent_display(&display).map(|_| ())
    })
    .await
    .unwrap_or_else(|error| Err(anyhow!(error)));
    if let Err(error) = completed {
        eprintln!("eukhe-daemon: RLM child display completion failed: {error:#}");
    }
}
