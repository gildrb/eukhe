//! The durable child-session host: [`SupervisorChildSessions`] as the
//! [`durable::RlmSubagentHost`] an `eukhe.rlm.child` task drives. The child
//! lifecycle (spawn, prompt, settle watch, report) lives in the parent's
//! durable task; this side only runs keyed supervisor primitives.
//!
//! Idempotency: a key this process already served answers from
//! [`DurableCalls`]; after a parent restart the supervisor is the record —
//! a spawn finds the child by its derived session id (resident, or reopened
//! by a `create` naming that id), a prompt rides the child's submission
//! dedupe (`admissionId` = the key), and cancel/delete of a child that is
//! already gone are no-ops.
//!
//! The first prompts of siblings that share a prompt-cache prefix (same
//! model, same cwd) are staggered behind the first one's first response
//! ([`super::first_prompt`]), so the others read the prefix it wrote.

use std::collections::{HashMap, HashSet};
use std::sync::PoisonError;

use eukhe_bend::rules::agent_tree::Patch;
use eukhe_core::agent_messaging::{
    create_agent_session_message_row, AgentFamilyRelationship, AgentSessionMessageRowPayload,
};
use eukhe_core::child_workspace::{
    run_check, unit_patch, CheckReport, CheckRun, ChildWorkspace, ScopedHandback, WorkspaceMode,
};
use eukhe_core::durable::children as durable;
use eukhe_types::daemon::agent_tree::{CheckPlace, CheckProgress};
use eukhe_types::daemon::{DaemonCommand, PromptInput, StreamingBehavior, WorkerLiveness};
use eukhe_types::input_origin::ChildFailure;
use eukhe_types::pi_ai::{Usage, UsageCost};

use super::first_prompt::{Cohort, FirstPromptGate, LeaderRead, Turn};
use super::RLM_CANCEL;
use super::{
    assert_thinking_supported, json, now_ms, resolve_child_model_from_settings, Arc, Context,
    Duration, Map, Path, Result, SupervisorChildSessions, SupervisorChildSessionsInner,
    UnpinnedChildModel, Value, PROMPT_TIMEOUT_MS, RENAME_TIMEOUT_MS, STATE_TIMEOUT_MS,
    WATCH_SETTLE_GRACE_MS,
};
use crate::timeouts;

/// Resolve the child model with the daemon `allowedModels` allowlist
/// enforced (the parent's cwd scopes the settings read), refusing a model
/// outside the allowlist loudly with the typed error; `unpinned` picks
/// what a request without `model` resolves (a subagent reads
/// `subagentDefaultModel`, main's worker runs on main's model). The
/// settings read (a synchronous file lock under `with_lock`) runs on the
/// blocking pool, so a contended settings lock never stalls this async
/// spawn path's Tokio worker.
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

/// The supervisor's error for a selector no resident worker answers.
const UNKNOWN_SESSION: &str = "Unknown active session:";

/// The `rlm.rename` refusal for a selector outside this session's family.
const NOT_OWN_FAMILY: &str =
    "rlm.rename can only rename the current session or one of its direct children";

/// The settle error of a child whose run ended while its parent was down.
const INTERRUPTED_ERROR: &str =
    "RLM child run was interrupted: the child stopped mid-run while its parent session was down";

/// The settle error of a child whose worker process is gone while its
/// probes were failing (no worker hosts it and none is coming).
const WORKER_EXITED_ERROR: &str = "Child worker exited: no live worker process hosts the child";

/// The first pause before a child prompt retries a supervisor that refused
/// its connect (a restart); each retry doubles it up to
/// [`SUPERVISOR_RETRY_MAX`].
const SUPERVISOR_RETRY_BASE: Duration = Duration::from_millis(100);
const SUPERVISOR_RETRY_MAX: Duration = Duration::from_secs(2);

/// Whether `child_dir`'s display entry names `child_id` and still says
/// `running` (no settle completed it); a missing entry reads `false`.
async fn display_running(child_dir: &Path, child_id: &str) -> Result<bool> {
    let child_dir = child_dir.to_path_buf();
    let child_id = child_id.to_owned();
    let display = tokio::task::spawn_blocking(move || {
        crate::rlm_ledger::read_rlm_subagent_display(&child_dir).is_some_and(|display| {
            display.child_id == child_id
                && display.status == crate::rlm_ledger::DisplayStatus::Running
        })
    })
    .await?;
    Ok(display)
}

/// Keyed calls this process already served, and the children it spawned.
#[derive(Default)]
pub(super) struct DurableCalls {
    /// Spawned children by durable session id.
    spawned: HashMap<String, durable::RlmChildSession>,
    /// Served prompt/cancel/delete keys.
    done: HashSet<String>,
    /// Durable ids of children whose run this process saw in flight: a
    /// resumed watch that later finds such a child idle saw it settle.
    seen_running: HashSet<String>,
    /// The cohort of each child this process created and has not prompted
    /// yet (its first prompt takes a turn in [`Self::first_prompts`]).
    cohorts: HashMap<String, Cohort>,
    /// The first-prompt gate of this host's children.
    first_prompts: FirstPromptGate,
}

impl SupervisorChildSessionsInner {
    fn durable_calls(&self) -> std::sync::MutexGuard<'_, DurableCalls> {
        self.durable_calls
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// Refresh the inherited model from the parent's live model reader (a
    /// parent that switched models since `create` spawns on the new one).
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
            self.identity
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .model = Some(model);
        }
    }

    /// The selector that reaches child `session_id`: its routing id when
    /// this process spawned it, else the durable session id (the supervisor
    /// wakes a passivated child by it).
    fn durable_selector(&self, session_id: &str) -> String {
        self.durable_calls().spawned.get(session_id).map_or_else(
            || session_id.to_owned(),
            |child| child.active_session_id.clone(),
        )
    }

    /// Send `make(selector)`; an unknown routing id retries once by the
    /// durable session id.
    async fn durable_command(
        &self,
        session_id: &str,
        timeout_ms: u64,
        make: impl Fn(&str) -> DaemonCommand,
    ) -> Result<Value> {
        let selector = self.durable_selector(session_id);
        match self.command(&make(&selector), timeout_ms).await {
            Err(error)
                if selector != session_id && format!("{error:#}").starts_with(UNKNOWN_SESSION) =>
            {
                self.command(&make(session_id), timeout_ms).await
            }
            other => other,
        }
    }

    /// Send `make(selector)` for keyed request `request` once; a child no
    /// worker answers has no run to `verb` (it is a no-op).
    async fn keyed_child_command(
        &self,
        request: durable::RlmChildCancelRequest,
        verb: &str,
        make: impl Fn(&str) -> DaemonCommand,
    ) -> Result<()> {
        if self.durable_calls().done.contains(&request.idempotency_key) {
            return Ok(());
        }
        match self
            .durable_command(
                &request.session_id,
                timeouts::derived().rlm_child_kill_timeout_ms,
                make,
            )
            .await
        {
            Err(error) if !format!("{error:#}").starts_with(UNKNOWN_SESSION) => {
                return Err(
                    error.context(format!("{verb} RLM child session {}", request.session_id))
                );
            }
            Ok(_) | Err(_) => {}
        }
        self.durable_calls().done.insert(request.idempotency_key);
        Ok(())
    }

    /// The resident session persisted under `session_id`, if any.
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
                .find(|summary| {
                    summary.get("sessionId").and_then(Value::as_str) == Some(session_id)
                })
                .cloned()
        }))
    }

    /// The child's cumulative usage from its `get_session_stats` (`tokens`
    /// and `cost`); `None` when the child reports none.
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

    /// The parent's message to a child (TS `spawnMessage`): the text
    /// labeled by its kind (`[task from parent]`, `[context from user via
    /// main]`, `[redirect from user via main]`: the model context, the
    /// labels the child system prompt names) and the parent's
    /// `agent_message` row carrying it (`details.id` the request's row id,
    /// the raw text as `details.message`, `details.deliveryKind`, the
    /// request's further details, the parent endpoint as `from`, no
    /// `target`), so the child renders a parent message instead of an
    /// unlabeled user row.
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

/// A `get_session_stats` reply's usage (TS `SessionStats.tokens` + `cost`).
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
            this.refresh_parent_model().await;
            // A worker without a pinned model (`workerModel` unset) runs on
            // main's model, never on `subagentDefaultModel`.
            let unpinned = if request.worker {
                UnpinnedChildModel::Parent
            } else {
                UnpinnedChildModel::SubagentDefault
            };
            let model = resolve_child_model_allowlisted(
                &this,
                request.model.as_deref(),
                "subagent",
                unpinned,
            )
            .await?;
            assert_thinking_supported(&this.agent_dir, request.thinking.as_deref(), &model)?;
            let mut identity = this.identity.lock().expect("identity lock").clone();
            identity.rlm_max_depth = request.max_depth;
            let child_dir = this.child_session_dir(&request.child.rlm_child_id, &identity)?;
            let child = if let Some(summary) = this.resident_child(&session_id).await? {
                // A rerun after a parent restart: the child is still resident.
                durable::RlmChildSession {
                    active_session_id: summary_str(&summary, "activeSessionId")
                        .unwrap_or_else(|| session_id.clone()),
                    session_id: session_id.clone(),
                    session_name: summary_str(&summary, "sessionName")
                        .unwrap_or_else(|| request.name.clone()),
                    session_dir: child_dir.to_string_lossy().into_owned(),
                    model,
                }
            } else {
                let thinking = request.thinking.as_deref().or(identity.thinking.as_deref());
                let parent_cwd = identity.working_dir()?.to_owned();
                let cwd = match request.workspace {
                    WorkspaceMode::Shared => parent_cwd,
                    // Idempotent: a rerun after a restart keeps the copy
                    // the child already works in. The copy leaves out the
                    // agent dir and the work root (a parent working in the
                    // home directory holds both): the daemon writes there,
                    // and a sibling's copy is staged there meanwhile.
                    WorkspaceMode::Isolated => {
                        let workspace = ChildWorkspace::at(
                            this.workspace_root(&request.child.rlm_child_id, &identity)?,
                        );
                        let work_root = eukhe_types::platform::dirs::work_root_of(&this.agent_dir);
                        let state: Vec<&Path> =
                            [Some(this.agent_dir.as_path()), work_root.as_deref()]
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
                let mut runtime_metadata = json!({
                    "kind": "subagent",
                    "rlmChildId": request.child.rlm_child_id,
                    "parentActiveSessionId": this.parent_active_session_id,
                    "rlmDepth": request.depth,
                    "createdAt": now_ms(),
                    // Main's worker: its own chat and the worker doctrine.
                    "worker": request.worker,
                });
                // The child's place in the agent tree (`treeRole`,
                // `treeScope`, `treePath`, `treeAllowance`,
                // `treeDeadline`): the child session reads it back, the
                // roster shows it.
                if let (Some(place), Some(metadata)) =
                    (&request.tree, runtime_metadata.as_object_mut())
                {
                    if let Value::Object(keys) = serde_json::to_value(place)? {
                        metadata.extend(keys);
                    }
                }
                // A create naming an existing storage reopens it, so a
                // passivated child is found again by the same id.
                let created = this
                    .create_child(
                        &request.child.rlm_child_id,
                        Some(&request.name),
                        Some(&request.prompt),
                        request.depth,
                        &model,
                        thinking,
                        &cwd,
                        &child_dir,
                        request.spawned_by_request_id.as_deref(),
                        Some(runtime_metadata),
                        &identity,
                        Some(&session_id),
                        request.acceptance.as_ref(),
                    )
                    .await?;
                this.durable_calls().cohorts.insert(
                    session_id.clone(),
                    Cohort {
                        model: model.clone(),
                        cwd,
                    },
                );
                durable::RlmChildSession {
                    active_session_id: created.active_session_id,
                    session_id: session_id.clone(),
                    session_name: created.session_name.unwrap_or_else(|| request.name.clone()),
                    session_dir: created.session_dir,
                    model,
                }
            };
            this.durable_calls()
                .spawned
                .insert(session_id, child.clone());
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
            // The kickoff rides prompt admission as the parent's
            // `agent_message` row; its content (the labeled task) is the
            // model context.
            let (content, kickoff) = this.kickoff(&request);
            let make = |selector: &str| DaemonCommand::Prompt {
                id: None,
                active_session_id: selector.to_owned(),
                message: content.clone(),
                input: PromptInput {
                    content: None,
                    // The images of a hand-over's user messages, in order:
                    // the child's input is the labeled text, then them.
                    images: (!request.images.is_empty()).then(|| json!(request.images)),
                    // A task waits for a running turn to end; context and
                    // a redirect join it at its next boundary (never
                    // inside a tool call).
                    streaming_behavior: request.kind.steers().then_some(StreamingBehavior::Steer),
                    queue_if_busy: None,
                    expand_prompt_templates: None,
                    source: Some(json!("rpc")),
                    agent_message_id: None,
                    custom_message: Some(kickoff.clone()),
                    queue_key: None,
                    prefix_messages: None,
                    // The child's submission dedupes by it: a rerun
                    // after a parent crash admits nothing twice.
                    admission_id: Some(key.clone()),
                    rlm_notice_nonce: None,
                    reply_to: None,
                },
                rest: Map::default(),
            };
            // A supervisor restart (its workers, this parent's and the
            // child's, live through it) refuses the connect before any
            // command is sent: the prompt waits for the supervisor to
            // accept again, within its budget, instead of failing the
            // child as undelivered. A follower's wait for its cohort's
            // leader (`first_prompt`) spends the same budget.
            let deadline = tokio::time::Instant::now() + Duration::from_millis(PROMPT_TIMEOUT_MS);
            let turn = {
                let mut calls = this.durable_calls();
                match calls.cohorts.remove(&request.session_id) {
                    Some(cohort) => calls.first_prompts.turn(cohort),
                    None => Turn::Open,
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
            let mut pause = SUPERVISOR_RETRY_BASE;
            loop {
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
                        outcome.map_err(|error| {
                            error
                                .context(format!("prompt RLM child session {}", request.session_id))
                        })?;
                        break;
                    }
                }
            }
            this.durable_calls().done.insert(key);
            // The leader's first response lands in the background: its
            // stats show usage, or it settles without one, or it cannot be
            // read; any of these releases its followers.
            if let Some(leader) = leader {
                let session_id = request.session_id;
                tokio::spawn(leader.watch(move || {
                    let (this, session_id) = (Arc::clone(&this), session_id.clone());
                    async move {
                        match this.child_usage(&session_id).await {
                            Ok(None) => {
                                match this.child_busy(&this.durable_selector(&session_id)).await {
                                    Ok(true) => LeaderRead::Running,
                                    Ok(false) => LeaderRead::Idle,
                                    Err(_) => LeaderRead::Done,
                                }
                            }
                            Ok(Some(_)) | Err(_) => LeaderRead::Done,
                        }
                    }
                }));
            }
            Ok(())
        })
    }

    fn wait_settled(
        &self,
        request: durable::RlmChildWaitRequest,
    ) -> durable::RlmHostFuture<'_, durable::RlmChildObservation> {
        let this = Arc::clone(&self.inner);
        Box::pin(async move {
            let selector = this.durable_selector(&request.session_id);
            let (this, request) = (&this, &request);
            let observe = move |state, progress, answer| async move {
                durable::RlmChildObservation {
                    state,
                    usage: this.child_usage(&request.session_id).await.ok().flatten(),
                    progress,
                    answer,
                    paused: false,
                    acceptance: None,
                    items: None,
                }
            };
            let seen_running = || {
                this.durable_calls()
                    .seen_running
                    .insert(request.session_id.clone());
            };
            let child_dir = {
                let identity = this.identity.lock().unwrap_or_else(PoisonError::into_inner);
                this.child_session_path(&request.rlm_child_id, &identity)
            };
            // A watch this process did not start (the parent restarted
            // mid-run: its death or the daemon's restart closed the child)
            // that never saw the run in flight while the child's display
            // entry still says `running` saw no settle anyone observed: a
            // child it finds idle had its run interrupted, so the child
            // settles as an error (TS relists such a child as `error`,
            // never as completed).
            let resumed = {
                let calls = this.durable_calls();
                !calls.spawned.contains_key(&request.session_id)
                    && !calls.seen_running.contains(&request.session_id)
            };
            let interrupted = || durable::RlmChildRunState::Failed {
                failure: ChildFailure::Interrupted,
                error: INTERRUPTED_ERROR.to_owned(),
            };
            let observed: Result<durable::RlmChildObservation> = async {
                let mut unsettled_resume =
                    resumed && display_running(&child_dir, &request.rlm_child_id).await?;
                if unsettled_resume {
                    // The non-waking probe first: the idle wait below wakes
                    // a passivated child, while a child no worker hosts
                    // stopped with its parent and stays passive (TS's
                    // in-process child died with the parent; only its
                    // roster row survives). A busy child was not
                    // interrupted: the watch sees its run from here on.
                    match this.child_busy(&selector).await {
                        Ok(true) => {
                            seen_running();
                            unsettled_resume = false;
                        }
                        Ok(false) => {}
                        Err(error) if format!("{error:#}").starts_with(UNKNOWN_SESSION) => {
                            return Ok(observe(interrupted(), None, None).await);
                        }
                        Err(error) => return Err(error),
                    }
                }
                this.wait_for_child(&selector, Duration::from_millis(request.timeout_ms))
                    .await;
                let outcome = this.child_outcome(&selector).await?;
                if outcome.state == durable::RlmChildRunState::Running {
                    seen_running();
                    // A paused child's wait is not its stall clock's.
                    return Ok(durable::RlmChildObservation {
                        paused: outcome.paused,
                        ..observe(outcome.state, outcome.progress, None).await
                    });
                }
                // Stability re-check: a prompt admitted to an idle worker
                // can read idle once before its run starts.
                tokio::time::sleep(Duration::from_millis(WATCH_SETTLE_GRACE_MS)).await;
                let outcome = this.child_outcome(&selector).await?;
                let state = match outcome.state {
                    // Running, or the run ended but the child's background
                    // jobs still run: it is alive, and their settlement
                    // wakes it.
                    state @ (durable::RlmChildRunState::Running
                    | durable::RlmChildRunState::Idle { .. }) => {
                        seen_running();
                        state
                    }
                    state @ durable::RlmChildRunState::Failed { .. } => state,
                    durable::RlmChildRunState::Answered { .. } if unsettled_resume => {
                        return Ok(observe(interrupted(), None, None).await);
                    }
                    state @ durable::RlmChildRunState::Answered { .. } => {
                        // The answered run completes the child's display
                        // entry, so a restarted parent relists it as
                        // completed.
                        super::lifecycle::complete_child_display(
                            child_dir.clone(),
                            request.rlm_child_id.clone(),
                        )
                        .await;
                        state
                    }
                };
                // A settled run carries the verdict of the child's
                // acceptance on its final state, as its harness read it,
                // and its account of its work list.
                Ok(durable::RlmChildObservation {
                    acceptance: outcome.acceptance,
                    items: outcome.items,
                    ..observe(state, outcome.progress, outcome.answer).await
                })
            }
            .await;
            let probe_error = match observed {
                Ok(observation) => return Ok(observation),
                Err(error) => error,
            };
            // A failed probe of a child whose worker process is gone
            // settles it; one whose worker lives (too busy to answer, or
            // restarting) is a failed poll, which the parent's watch
            // counts (rule H5: CHILD_POLL_FAILURES in a row report it
            // unreachable).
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
                WorkerLiveness::Gone => Ok(observe(
                    durable::RlmChildRunState::Failed {
                        failure: ChildFailure::WorkerExited,
                        error: WORKER_EXITED_ERROR.to_owned(),
                    },
                    None,
                    None,
                )
                .await),
            }
        })
    }

    /// Abort the child's run and kill its background jobs (`rlmCancel`): a
    /// cancelled subagent's own jobs end with it.
    fn cancel(&self, request: durable::RlmChildCancelRequest) -> durable::RlmHostFuture<'_, ()> {
        let this = Arc::clone(&self.inner);
        Box::pin(async move {
            this.keyed_child_command(request, "cancel", |selector| DaemonCommand::Abort {
                id: None,
                active_session_id: selector.to_owned(),
                rest: Map::from_iter([(RLM_CANCEL.to_owned(), Value::Bool(true))]),
            })
            .await
        })
    }

    /// The `rlm` kill path (`kill_child` with `ChildCloseReason::Killed`):
    /// a plain kill, no ledger delete, so the session stays.
    fn stop(&self, request: durable::RlmChildCancelRequest) -> durable::RlmHostFuture<'_, ()> {
        let this = Arc::clone(&self.inner);
        Box::pin(async move {
            this.keyed_child_command(request, "stop", |selector| DaemonCommand::Kill {
                id: None,
                active_session_id: selector.to_owned(),
                rest: Map::default(),
            })
            .await
        })
    }

    /// `pause_workers` / `resume_workers` with `ownRun` on the child: its
    /// own run and its tree pause or resume (a passivated child wakes for
    /// it, keyed by its durable session id).
    fn pause(&self, request: durable::RlmChildPauseRequest) -> durable::RlmHostFuture<'_, ()> {
        let this = Arc::clone(&self.inner);
        Box::pin(async move {
            this.durable_command(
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

    /// A typed session command on the child, as if typed there: a prompt
    /// the child's prompt path classifies and runs on its session (a
    /// stopped child wakes for it, keyed by its durable session id).
    fn session_command(
        &self,
        request: durable::RlmChildCommandRequest,
    ) -> durable::RlmHostFuture<'_, ()> {
        let this = Arc::clone(&self.inner);
        Box::pin(async move {
            this.durable_command(&request.session_id, PROMPT_TIMEOUT_MS, |selector| {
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
            // The `rlmLedgerDelete` marker tells the supervisor this kill is
            // a delete (a plain stop must not tombstone the child).
            let killed = this
                .durable_command(
                    &request.session_id,
                    timeouts::derived().rlm_child_kill_timeout_ms,
                    |selector| DaemonCommand::Kill {
                        id: None,
                        active_session_id: selector.to_owned(),
                        rest: Map::from_iter([
                            ("rlmLedgerDelete".to_owned(), json!("user")),
                            ("rlmChildId".to_owned(), json!(request.rlm_child_id)),
                        ]),
                    },
                )
                .await;
            match killed {
                // Already gone: a rerun of a delete that completed.
                Err(error) if !format!("{error:#}").starts_with(UNKNOWN_SESSION) => {
                    return Err(error);
                }
                Ok(_) | Err(_) => {}
            }
            // A deleted child's workspace stays as it is: its partial work
            // applies only when the parent absorbs it.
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
                // A roster read is a snapshot: an unreachable child keeps
                // its durable row without live facts.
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

    /// The rename is daemon-owned: the supervisor's live rename route
    /// reserves the name across the agent family, wakes a passivated
    /// target, and appends a child's RLM ledger rename. A parent-directed
    /// rename carries `renamedBy: "parent"` so the child's transcript
    /// notice names it; a self rename routes through the supervisor to this
    /// very worker.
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
                    this.command(&rename(&own, None), RENAME_TIMEOUT_MS)
                        .await
                        .map_err(|error| error.context(format!("rename session \"{own}\"")))?;
                }
                durable::RlmRenameTarget::Child { session_id } => {
                    let parent = AgentFamilyRelationship::Parent.as_str();
                    this.durable_command(session_id, RENAME_TIMEOUT_MS, |selector| {
                        rename(selector, Some(parent))
                    })
                    .await
                    .map_err(|error| {
                        error.context(format!("rename RLM child session {session_id}"))
                    })?;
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
            let root = {
                let identity = this.identity.lock().unwrap_or_else(PoisonError::into_inner);
                this.workspace_root(&request.rlm_child_id, &identity)?
            };
            let workspace = ChildWorkspace::at(root);
            if !workspace.is_created() {
                return Ok(None);
            }
            // The child stops first (its kernel and background jobs with
            // its worker), as for a delete: it writes nothing during or
            // after the merge, and a later wake starts its kernel in the
            // handed-back workspace. A plain kill: the session stays. A
            // rerun after the record does not stop a child woken since.
            if !workspace.is_handed_back() {
                let killed = this
                    .durable_command(
                        &request.session_id,
                        timeouts::derived().rlm_child_kill_timeout_ms,
                        |selector| DaemonCommand::Kill {
                            id: None,
                            active_session_id: selector.to_owned(),
                            rest: Map::default(),
                        },
                    )
                    .await;
                match killed {
                    // Already gone: an ended worker, or a rerun after the kill.
                    Err(error) if !format!("{error:#}").starts_with(UNKNOWN_SESSION) => {
                        return Err(error.context(format!(
                            "stop RLM child session {} before its hand-back",
                            request.session_id
                        )));
                    }
                    Ok(_) | Err(_) => {}
                }
            }
            // The integration waits for no check: the checks run after it
            // (`check`), in the copies it leaves.
            let handback = workspace
                .hand_back_scoped(&this.agent_dir, &request.units, &request.scope)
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
            let root = {
                let identity = this.identity.lock().unwrap_or_else(PoisonError::into_inner);
                this.workspace_root(&request.rlm_child_id, &identity)?
            };
            let workspace = ChildWorkspace::at(root);
            if !workspace.is_created() {
                return Ok(None);
            }
            let parent_cwd = this
                .identity
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .working_dir()?
                .to_owned();
            let agent_dir = this.agent_dir.clone();
            let cwd = parent_cwd.clone();
            let config = tokio::task::spawn_blocking(move || {
                eukhe_core::settings::SettingsManager::create(Path::new(&cwd), &agent_dir)
                    .get_agent_tree_check()
            })
            .await
            .context("the agent tree check settings read task join failed")?;
            let report = |place| {
                let (child, progress) = (request.rlm_child_id.clone(), progress.clone());
                move |report: CheckReport| {
                    // No frontend listening is no error.
                    let _heard = progress.send(CheckProgress {
                        child: child.clone(),
                        place,
                        command: report.command,
                        elapsed_ms: report.elapsed_ms,
                        phase: report.phase,
                    });
                }
            };
            // The hand-back's record (a repeat returns it, taking nothing).
            let handback = workspace
                .hand_back_scoped(&this.agent_dir, &request.units, &request.scope)
                .await
                .with_context(|| {
                    format!(
                        "read RLM child {}'s hand-back (session {})",
                        request.rlm_child_id, request.session_id
                    )
                })?;
            // The child's own check runs in its checkout over what it
            // changed (a rerun after the checkout closed has none left).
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
            // The parent's check runs over what was taken.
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
            let root = {
                let identity = this.identity.lock().unwrap_or_else(PoisonError::into_inner);
                this.workspace_root(&request.rlm_child_id, &identity)?
            };
            let workspace = ChildWorkspace::at(root);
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
            let root = {
                let identity = this.identity.lock().unwrap_or_else(PoisonError::into_inner);
                this.workspace_root(&request.rlm_child_id, &identity)?
            };
            let workspace = ChildWorkspace::at(root);
            if !workspace.is_created() || workspace.is_handed_back() {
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

// The kill cascade (TS `closeSessionOnce(reason)` closes the session's
// resident children with the same reason before the session's own close).
impl SupervisorChildSessions {
    /// Close the durable child sessions `session_ids` names with `reason`
    /// (the `rlmCloseReason` marker rides the `kill`). A child no worker
    /// answers is already closed; the first other failure is returned after
    /// every child was tried.
    ///
    /// # Errors
    ///
    /// A child's `kill` failed.
    pub(crate) async fn close_durable_children(
        &self,
        session_ids: &[String],
        reason: super::ChildCloseReason,
    ) -> Result<()> {
        let mut first_error = None;
        for session_id in session_ids {
            let killed = self
                .inner
                .durable_command(
                    session_id,
                    timeouts::derived().rlm_child_kill_timeout_ms,
                    |selector| {
                        let mut rest = Map::new();
                        if let Some(marker) = reason.wire_marker() {
                            rest.insert("rlmCloseReason".to_owned(), json!(marker));
                        }
                        DaemonCommand::Kill {
                            id: None,
                            active_session_id: selector.to_owned(),
                            rest,
                        }
                    },
                )
                .await;
            match killed {
                Err(error) if !format!("{error:#}").starts_with(UNKNOWN_SESSION) => {
                    first_error.get_or_insert_with(|| {
                        error.context(format!("close RLM child session {session_id}"))
                    });
                }
                Ok(_) | Err(_) => {
                    self.inner.durable_calls().spawned.remove(session_id);
                }
            }
        }
        first_error.map_or(Ok(()), Err)
    }
}

impl crate::worker::Worker {
    /// The kill cascade of the hosted session: close every live child of
    /// its main conversation (spawned ones, by their durable session id)
    /// with `reason`. Best-effort like the TS kill handler's
    /// `.catch(() => undefined)`: failures are logged, never fail the close.
    pub(crate) async fn close_rlm_children(
        &self,
        hosted: &crate::worker::HostedSession,
        reason: super::ChildCloseReason,
    ) {
        let Some(host) = self.rlm_children.get() else {
            return;
        };
        let listed = async {
            let main = hosted.main()?;
            let records = durable::list_children(
                hosted.harness(),
                main.id(),
                &eukhe_chord::context::BACKGROUND_CONTEXT,
            )
            .await?;
            anyhow::Ok(
                records
                    .into_iter()
                    .filter_map(|record| record.entry.session_id)
                    .collect::<Vec<_>>(),
            )
        }
        .await;
        let session_ids = match listed {
            Ok(session_ids) => session_ids,
            Err(error) => {
                eprintln!("eukhe-daemon: listing RLM children at close failed: {error:#}");
                return;
            }
        };
        if let Err(error) = host.close_durable_children(&session_ids, reason).await {
            eprintln!("eukhe-daemon: RLM child close failed: {error:#}");
        }
    }
}

#[cfg(test)]
mod tests;
