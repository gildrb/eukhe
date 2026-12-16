//! Supervisor `send_message` arm: agent-to-agent message routing.
//!
//! Port of the `send_message` block in `modes/daemon/daemon-supervisor.ts`:
//! resolve the source and target workers, refuse self-targeting, then route
//! `worker_deliver_message` to the target with sender info from the source
//! session (agent origin) or the sending client (CLI origin). An agent
//! reaches only its parent and its own children: the kin check
//! ([`crate::kin_gate`]) runs before any delivery and before a wake. A
//! target that is not resident is woken from the saved-session catalog:
//! the selector resolves to a session file (`session_catalog.rs`), a
//! resident worker hosting the file is reused, and otherwise a new worker
//! spawns over it (the headless resume machinery).

use std::sync::Arc;

use anyhow::{anyhow, Result};
use eukhe_types::daemon::{AgentMessageAudience, DaemonCommand, DaemonWorkerCommand};
use serde_json::{json, Map, Value};

use crate::backpressure::RouteAdmission;
use crate::headless_parent::HeadlessTarget;
use crate::protocol::{response_failure, response_success, DaemonResponse};
use crate::registry::ResidentWorker;
use crate::supervisor::Supervisor;

/// The route budget of the sender-summary read and of the delivery. The
/// worker queues a delivered message and answers at once (it does not wait
/// for a turn), so a live worker answers well inside this bound; a wedged
/// target fails the send in 30 s instead of holding the sender's tool call
/// for the 24 h turn budget of `routing::WORKER_REQUEST_TIMEOUT_MS`.
const MESSAGE_ROUTE_TIMEOUT_MS: u64 = 30_000;

/// An agent endpoint. A headless sender carries its roster row; a target
/// carries its outbound connection.
enum Route<Parent> {
    /// A session worker (resident, or woken from its saved session).
    Worker(Arc<ResidentWorker>),
    Headless(Parent),
}

impl Supervisor {
    /// `send_message`: route to the target worker as `worker_deliver_message`,
    /// or to the registered headless parent the target names. An unknown
    /// target is not final: the supervisor wakes the saved session the
    /// selector names (catalog resolve + worker reuse) before giving up
    /// with the TS unknown-session error.
    pub(crate) async fn handle_send_message(
        self: &Arc<Self>,
        command_id: &str,
        client_id: &str,
        command: &DaemonCommand,
    ) -> DaemonResponse {
        match self.route_message(client_id, command).await {
            Ok(data) => response_success(Some(command_id), "send_message", data),
            Err(error) => response_failure(Some(command_id), "send_message", &error, None),
        }
    }

    async fn route_message(
        self: &Arc<Self>,
        client_id: &str,
        command: &DaemonCommand,
    ) -> Result<Option<Value>, String> {
        let DaemonCommand::SendMessage {
            target_active_session_id,
            message,
            from_active_session_id,
            delivery_mode,
            audience,
            worker_token,
            ..
        } = command
        else {
            return Err("invalid command".to_owned());
        };
        let audience = audience.unwrap_or(AgentMessageAudience::Family);
        let detailed = |error: anyhow::Error| format!("{error:#}");
        let unknown = || format!("Unknown active session: {target_active_session_id}");
        let self_target = "Agent messaging cannot target the sending session";
        // Source first, like the TS supervisor: an unknown source answers
        // with the same unknown-session error as an unknown target. A
        // registered headless parent sends as itself (its children reach
        // it the same way).
        let source = match from_active_session_id {
            Some(id) => Some(match self.registry.resolve(id).await {
                Ok(resident) => Route::Worker(resident),
                Err(_) => Route::Headless(
                    self.headless_parents
                        .sender(id)
                        .ok_or_else(|| format!("Unknown active session: {id}"))?,
                ),
            }),
            None => None,
        };
        // Peer delivery bypasses the kin gate, so it authenticates the
        // sender's worker token against the resolved source resident. A
        // headless source has no worker token and cannot use peer delivery.
        let kin = match audience {
            AgentMessageAudience::Peer => {
                let denied = "Worker authentication failed";
                let (Some(Route::Worker(resident)), Some(token)) =
                    (&source, worker_token.as_deref())
                else {
                    return Err(denied.to_owned());
                };
                let requester = self.registry.find_by_token(token).await.ok_or(denied)?;
                if !Arc::ptr_eq(resident, &requester) {
                    return Err(denied.to_owned());
                }
                None
            }
            // A CLI-origin send is a user's. Agents reach only parent or children.
            AgentMessageAudience::Family => match &source {
                Some(Route::Worker(resident)) => {
                    Some(self.kin_view(resident).await.map_err(detailed)?)
                }
                Some(Route::Headless(parent)) => Some(
                    self.kin_view_of(parent.session_file.as_deref(), &parent.session_id)
                        .await
                        .map_err(detailed)?,
                ),
                None => None,
            },
        };
        // The source summary, once read (the wake reads it for its scope;
        // the sender endpoint reuses it).
        let mut source_summary: Option<Value> = None;
        // A registered headless parent first: it runs in its client, and
        // a wake must never launch a worker over its leased storage. Peer
        // delivery is worker-to-worker, so a headless target is not
        // addressable as a peer.
        let target: Route<HeadlessTarget> = if let Some(parent) =
            self.headless_parents.target(target_active_session_id)
        {
            if audience == AgentMessageAudience::Peer {
                return Err(unknown());
            }
            if matches!(&source, Some(Route::Headless(sender)) if sender.session_id == parent.session_id)
            {
                return Err(self_target.to_owned());
            }
            if let Some(kin) = &kin {
                kin.admit(
                    parent.session_file.as_deref(),
                    &parent.session_id,
                    target_active_session_id,
                )?;
            }
            Route::Headless(parent)
        } else {
            let resident = match self.registry.resolve(target_active_session_id).await {
                Ok(resident) => resident,
                Err(_) if audience == AgentMessageAudience::Peer => return Err(unknown()),
                Err(error) => {
                    // Only a wake needs the sender's cwd before the self-target
                    // guard. Borrow the same summary for the later endpoint.
                    let wake_source = if let Some(Route::Worker(sender)) = &source {
                        let summary = self.source_worker_summary(sender).await.map_err(detailed)?;
                        let summary: &Value = source_summary.insert(summary);
                        Some((sender, summary))
                    } else {
                        None
                    };
                    match self
                        .wake_saved_target(
                            &error,
                            target_active_session_id,
                            wake_source,
                            kin.as_ref(),
                            /*script*/ None,
                        )
                        .await
                    {
                        WakeOutcome::Woken(resident) => resident,
                        WakeOutcome::Unknown => return Err(unknown()),
                        WakeOutcome::Failed(error) => return Err(error),
                    }
                }
            };
            if matches!(&source, Some(Route::Worker(sender)) if Arc::ptr_eq(sender, &resident)) {
                return Err(self_target.to_owned());
            }
            if audience == AgentMessageAudience::Peer {
                self.require_available_worker_client(&resident)
                    .await
                    .map_err(|error| error.to_string())?;
            }
            if let Some(kin) = &kin {
                let file = resident.descriptor.lock().await.session_file.clone();
                kin.admit(
                    file.as_deref().map(std::path::Path::new),
                    &resident.worker_id,
                    target_active_session_id,
                )?;
            }
            Route::Worker(resident)
        };
        let sender = match &source {
            Some(Route::Worker(source)) => {
                // The wake already read the summary for its scope; every
                // other path reads it here (the TS sender endpoint comes
                // from the roster summary).
                let summary = match source_summary {
                    Some(summary) => summary,
                    None => self.source_worker_summary(source).await.map_err(detailed)?,
                };
                sender_endpoint_from_summary(&summary, client_id)
            }
            // A headless parent's endpoint is its registered roster row.
            Some(Route::Headless(parent)) => {
                sender_endpoint_from_summary(&parent.summary, client_id)
            }
            // CLI origin: the TS worker attributes client-sent messages to
            // the client id (`createAgentSessionMessageSender`).
            None => json!({ "clientId": client_id }),
        };
        let payload = |target_active_session_id| {
            serde_json::to_value(DaemonWorkerCommand::WorkerDeliverMessage {
                id: None,
                target_active_session_id,
                message: message.clone(),
                sender,
                delivery_mode: delivery_mode.clone(),
                audience: crate::peer_client::audience_field(audience),
                rest: Map::default(),
            })
            .map_err(|error| format!("invalid delivery command: {error}"))
        };
        match target {
            Route::Headless(parent) => self
                .deliver_to_headless_parent(
                    &parent,
                    payload(parent.session_id.clone())?,
                    std::time::Duration::from_millis(MESSAGE_ROUTE_TIMEOUT_MS),
                )
                .await
                .map(Some)
                .map_err(|error| error.to_string()),
            Route::Worker(resident) => {
                let response = self
                    .route_command_typed(
                        &resident,
                        "worker_deliver_message",
                        payload(resident.worker_id.clone())?,
                        MESSAGE_ROUTE_TIMEOUT_MS,
                        RouteAdmission::SupervisorInternal,
                    )
                    .await
                    .map_err(detailed)?;
                if response.success {
                    Ok(response.data)
                } else {
                    Err(response
                        .error
                        .unwrap_or_else(|| "delivery failed".to_owned()))
                }
            }
        }
    }

    /// The send source's live session summary (`get_state`), strict: the
    /// read's error fails the send (the roster's own `worker_summary`
    /// downgrades an unreachable worker to a recovering row instead).
    async fn source_worker_summary(&self, resident: &Arc<ResidentWorker>) -> Result<Value> {
        let state = self
            .route_command_typed(
                resident,
                "get_state",
                json!({}),
                MESSAGE_ROUTE_TIMEOUT_MS,
                RouteAdmission::Control,
            )
            .await?;
        if !state.success {
            return Err(anyhow!(
                "{}",
                state
                    .error
                    .unwrap_or_else(|| "source state unavailable".to_string())
            ));
        }
        state
            .data
            .ok_or_else(|| anyhow!("source session state unavailable"))
    }

    /// Wake the saved session an unknown target selector names (the TS
    /// `send_message` wake block): catalog-resolve the selector, reuse a
    /// resident worker that already hosts the file, or spawn one over it.
    /// `Unknown` keeps the caller's unknown-session error; `Failed` carries
    /// the wake's own error (a catalog ambiguity outranks the miss, like
    /// the TS `Ambiguous session selector` propagation). An agent sender's
    /// `kin` view refuses a session that is not its parent or child before
    /// anything wakes. `script` is the faux script file an attach's
    /// `recoveryConfig` names (a scripted client's create config, the
    /// verification seam): the woken worker runs it as a create's would.
    pub(crate) async fn wake_saved_target(
        self: &Arc<Self>,
        resolve_error: &anyhow::Error,
        selector: &str,
        source: Option<(&Arc<ResidentWorker>, &Value)>,
        kin: Option<&crate::kin_gate::KinView>,
        script: Option<&str>,
    ) -> WakeOutcome {
        let rendered = resolve_error.to_string();
        if !rendered.starts_with("Unknown active session:") {
            return WakeOutcome::Failed(rendered);
        }
        // The catalog scope: the source session's cwd and session dir when
        // the send is agent-origin, the supervisor's defaults otherwise
        // (TS `source?.summary.cwd ?? defaultSessionConfig.cwd`).
        let cwd = source
            .and_then(|(_, summary)| summary.get("cwd"))
            .and_then(Value::as_str)
            .map(str::to_string)
            .or_else(|| {
                std::env::current_dir()
                    .ok()
                    .map(|dir| dir.to_string_lossy().to_string())
            })
            .unwrap_or_else(|| "/".to_string());
        let sessions_dir = match source {
            Some((resident, _)) => {
                let descriptor = resident.descriptor.lock().await;
                descriptor
                    .session_dir
                    .as_deref()
                    .map(crate::paths::expand_tilde)
            }
            None => None,
        };
        let sessions_dir = match sessions_dir
            .unwrap_or_else(|| crate::paths::sessions_dir(&self.options.agent_dir))
        {
            Ok(dir) => dir,
            Err(error) => return WakeOutcome::Failed(error.to_string()),
        };
        let archive_dir = crate::session_archive::archive_dir(&self.options.agent_dir);
        let info = match crate::session_catalog::resolve_saved_session(
            &sessions_dir,
            &archive_dir,
            selector,
            &cwd,
        ) {
            Ok(Some(info)) => info,
            // The saved-session catalog misses RLM children: they
            // persist in the parent's session-artifacts tree, not the
            // sessions dir. The spawn ledger still tracks them, so a
            // child selector falls back to its live edges (child id,
            // session id, or name) and wakes the child's own file.
            Ok(None) => {
                return match self.wake_ledger_child(selector, kin).await {
                    Some(outcome) => outcome,
                    None => WakeOutcome::Unknown,
                }
            }
            Err(error) => return WakeOutcome::Failed(error.to_string()),
        };
        if let Some(Err(refusal)) = kin.map(|kin| kin.admit(Some(&info.path), selector, selector)) {
            return WakeOutcome::Failed(refusal);
        }
        let session_path = info.path.to_string_lossy().to_string();
        // A registered headless parent's storage is leased by its client
        // process: it is reached over its registration, never woken.
        if self.headless_parents.hosts_file(&info.path) {
            return WakeOutcome::Failed(format!(
                "Session {selector} runs in a headless client, not in this daemon"
            ));
        }
        // Reuse before spawning (TS `createOrReuseWorker`): a resident
        // worker already hosting the file serves the wake.
        if let Some(resident) = self.registry.find_by_session_file(&session_path).await {
            return WakeOutcome::Woken(resident);
        }
        // The wake create: one worker over the saved file (the headless
        // resume path), carrying the session's own cwd. The persisted
        // header depth rides `config.rlmDepth` - the key launch_worker
        // copies into the DURABLE create command's rest, where the
        // supervisor's parent-owned passivation fence reads it (a root's
        // header depth of 0 restates its rootness).
        let mut config = json!({ "cwd": info.cwd, "rlmDepth": info.rlm_depth });
        if let Some(script) = script {
            config["script"] = json!(script);
        }
        let create = DaemonCommand::Create {
            id: None,
            session_path: Some(session_path.clone()),
            continue_recent: Some(false),
            no_session: None,
            name: None,
            config: Some(config),
            runtime_metadata: None,
            lifecycle: None,
            env: None,
            launch_env: None,
            rest: Map::default(),
        };
        self.launch_revival_wake(create, &session_path).await
    }

    /// Launch one revival create under the caller's route budget. The
    /// launch detaches and runs to completion (the round-7 bots' finding:
    /// dropping the future skipped the launch's own cleanup); a timeout
    /// tries the join lookup first and answers with the retryable budget
    /// note otherwise. A launch refusal joins the rival resident that won
    /// the session lease (the concurrent-wake race).
    pub(crate) async fn launch_revival_wake(
        self: &Arc<Self>,
        create: DaemonCommand,
        session_file: &str,
    ) -> WakeOutcome {
        let launch = tokio::spawn({
            let supervisor = Arc::clone(self);
            async move { supervisor.launch_worker(&create, None).await }
        });
        let launched = tokio::time::timeout(
            std::time::Duration::from_millis(crate::supervisor::ROUTE_TIMEOUT_MS),
            launch,
        )
        .await;
        match launched {
            Ok(Ok(Ok((resident, _create_summary)))) => {
                self.refresh_roster_entry(&resident).await;
                WakeOutcome::Woken(resident)
            }
            Ok(Ok(Err(error))) => {
                if let Some(resident) = self.registry.find_by_session_file(session_file).await {
                    return WakeOutcome::Woken(resident);
                }
                WakeOutcome::Failed(format!("{error:#}"))
            }
            Ok(Err(join_error)) => {
                WakeOutcome::Failed(format!("the revival launch task: {join_error}"))
            }
            Err(_budget) => {
                if let Some(resident) = self.registry.find_by_session_file(session_file).await {
                    return WakeOutcome::Woken(resident);
                }
                WakeOutcome::Failed(
                    "the revival launch exceeded the route budget; retry the command".to_string(),
                )
            }
        }
    }
}

impl Supervisor {
    /// The deferred ledger fallback for the `send_message` wake: resolve
    /// a selector the saved-session catalog missed against the spawn
    /// ledger's live child edges (the child id, the child's session-id
    /// file stem, or the child's name), then wake one worker over the
    /// child's session file - the daemon-default ledger the spawn
    /// admission appends to (TS `rlmSpawnLedger()`). `None` keeps the
    /// caller's unknown-session error; `Some(Failed)` carries the wake's
    /// own error (an ambiguous selector outranks the miss, like the
    /// catalog's). An agent sender's `kin` view keeps only its own
    /// children (and parent) among the matches, and refuses when every
    /// match is outside them.
    async fn wake_ledger_child(
        self: &Arc<Self>,
        selector: &str,
        kin: Option<&crate::kin_gate::KinView>,
    ) -> Option<WakeOutcome> {
        let ledger = match self.rlm_spawn_ledger_for(None).await {
            Ok(ledger) => ledger,
            Err(error) => return Some(WakeOutcome::Failed(error.to_string())),
        };
        let edges = match ledger.live_edges() {
            Ok(edges) => edges,
            Err(error) => return Some(WakeOutcome::Failed(error.to_string())),
        };
        let mut matches: Vec<&crate::rlm_ledger::RlmLedgerEdge> = edges
            .iter()
            .filter(|edge| ledger_edge_matches(edge, selector))
            .collect();
        if let Some(kin) = kin {
            let mut refusal = None;
            matches.retain(|edge| {
                match kin.admit(Some(std::path::Path::new(&edge.child)), selector, selector) {
                    Ok(()) => true,
                    Err(refused) => {
                        refusal.get_or_insert(refused);
                        false
                    }
                }
            });
            if let (true, Some(refusal)) = (matches.is_empty(), refusal) {
                return Some(WakeOutcome::Failed(refusal));
            }
        }
        match matches.len() {
            0 => None,
            1 => {
                let edge = matches.pop().expect("one match");
                let session_file = edge.child.clone();
                // The create names no cwd: launch_worker takes the one the
                // child's session recorded, and refuses when there is none.
                let depth =
                    crate::session_store::read_session_info(std::path::Path::new(&session_file))
                        .map_or(edge.depth, |info| info.rlm_depth);
                Some(
                    self.launch_ledger_child_wake(&session_file, &edge.child_id, depth)
                        .await,
                )
            }
            _ => Some(WakeOutcome::Failed(format!(
                "Ambiguous session selector \"{selector}\""
            ))),
        }
    }

    /// Spawn one worker over a ledger child's session file (the same
    /// create the saved-session wake uses), with the same concurrent-wake
    /// protections the roster wake carries: reuse before launch, and a
    /// launch refusal joins the rival's registered resident instead of
    /// failing the command (the second bot round's finding: the durable-id
    /// path is the revival children actually take).
    async fn launch_ledger_child_wake(
        self: &Arc<Self>,
        session_file: &str,
        child_id: &str,
        depth: u32,
    ) -> WakeOutcome {
        // Reuse before spawning (TS `createOrReuseWorker`): a concurrent
        // revival may already host the file.
        if let Some(resident) = self.registry.find_by_session_file(session_file).await {
            return WakeOutcome::Woken(resident);
        }
        let create = DaemonCommand::Create {
            id: None,
            session_path: Some(session_file.to_string()),
            continue_recent: Some(false),
            no_session: None,
            name: None,
            // The child identity rides the fields the launch path reads:
            // `config.rlmDepth` + `runtime_metadata.rlmChildId` are the
            // keys launch_worker copies into the DURABLE create command's
            // rest (the supervisor's parent-owned passivation fence reads
            // `create_command.rest.rlmDepth`); a bare create `rest` is
            // never read there. Without the identity the revived child's
            // fence sees a root and never re-passivates.
            config: Some(json!({ "rlmDepth": depth })),
            runtime_metadata: Some(json!({ "kind": "subagent", "rlmChildId": child_id })),
            lifecycle: None,
            env: None,
            launch_env: None,
            rest: Map::default(),
        };
        self.launch_revival_wake(create, session_file).await
    }
}

/// Whether a ledger child edge answers a wake selector: by its recorded
/// name, its RLM child id, or its persisted session id (the session-file
/// stem).
fn ledger_edge_matches(edge: &crate::rlm_ledger::RlmLedgerEdge, selector: &str) -> bool {
    edge.name == selector
        || edge.child_id == selector
        || std::path::Path::new(&edge.child)
            .file_stem()
            .is_some_and(|stem| stem == selector)
}

/// Sender endpoint for an agent-origin message: the source session's live
/// summary (the TS supervisor reads the same fields from its roster
/// entry).
fn sender_endpoint_from_summary(summary: &Value, client_id: &str) -> Value {
    let mut sender = json!({
        "activeSessionId": summary
            .get("activeSessionId")
            .or_else(|| summary.get("id"))
            .cloned()
            .unwrap_or(Value::Null),
        "sessionId": summary.get("sessionId").cloned().unwrap_or(Value::Null),
        "runtimeKind": summary
            .get("runtimeKind")
            .cloned()
            .unwrap_or_else(|| json!("top-level")),
        "clientId": client_id,
    });
    if let Some(name) = summary.get("sessionName").and_then(Value::as_str) {
        if !name.is_empty() {
            sender["sessionName"] = json!(name);
        }
    }
    // The durable parent edge rides the supervisor-routed endpoint too (the
    // peer transport's sender block already carries it), so the receiving
    // session can label the delivery by its TRUE relationship.
    for field in [
        "parentActiveSessionId",
        "parentSessionId",
        "parentSessionPath",
    ] {
        if let Some(value) = summary
            .get(field)
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
        {
            sender[field] = json!(value);
        }
    }
    sender
}

/// The wake outcome for an unknown `send_message` target.
pub(crate) enum WakeOutcome {
    /// The saved session was woken (or reused); the resident serves it.
    Woken(Arc<ResidentWorker>),
    /// No saved session matched: the caller answers with the TS
    /// unknown-session error.
    Unknown,
    /// The wake itself failed; the error is final.
    Failed(String),
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::registry::ResidentWorker;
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
}
