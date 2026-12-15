//! The owned-session and worker-recovery surface (protocol breadth wave
//! b9): the supervisor arms for `complete_owned_session`,
//! `promote_owned_session`, and `retry_worker` (TS daemon-supervisor
//! `case "complete_owned_session"` / `case "promote_owned_session"` /
//! `case "retry_worker"` + `promoteOwnedWorker` / `retryWorkerRecovery`).
//!
//! A worker is client-owned while its descriptor carries `ownerClientId`
//! (the creating client's id, stamped by `handle_create`). `complete`/`
//! promote` move that ownership: completing stops the owned worker (the
//! TS `stopWorker` cleanup), promoting clears the owner so the session
//! outlives its creating client. `retry_worker` is the supervisor's
//! manual recovery trigger (the audit's fix: the Rust supervisor
//! previously routed it to the worker, which answered the unknown-worker
//! error instead of recovering).

use std::sync::Arc;

use serde_json::{json, Value};

use eukhe_types::daemon::{DaemonCommand, DaemonWorkerLifecycle};

use crate::backpressure::RouteAdmission;
use crate::descriptor::persist_worker;
use crate::protocol::{local_reply, response_failure, response_success};
use crate::registry::ResidentWorker;
use crate::supervisor::{Supervisor, ROUTE_TIMEOUT_MS};

/// No resident session answers to the selector.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("Unknown active session: {selector}")]
pub(crate) struct UnknownActiveSession {
    pub(crate) selector: String,
}

impl Supervisor {
    /// Resolve the resident a `retry_worker` targets: the direct match on
    /// the root active session id or the root persisted session id (TS
    /// `direct`), then the generic selector resolution. This is the ONE
    /// descriptor-scan primitive behind the owned-session arms
    /// (`complete_owned_session`, `promote_owned_session`,
    /// `retry_worker`), so the boot-reconciliation quarantine fences
    /// HERE, by construction: a quarantined resident's descriptor never
    /// matches — a `retry_worker` with a superseded durable id must not
    /// reach the live-but-unreconciled worker (its summary would name the
    /// wrong session, and a disconnected one would RELAUNCH the stale
    /// persisted create path). The refusal reads as the unknown session —
    /// the conservative miss, never a route on the unreconciled identity.
    async fn resolve_retry_target(
        &self,
        selector: &str,
    ) -> Result<Arc<ResidentWorker>, UnknownActiveSession> {
        for resident in self.registry.list().await {
            if resident.identity_quarantined() {
                continue;
            }
            let matches = {
                let descriptor = resident.descriptor.lock().await;
                descriptor.root_active_session_id == selector
                    || descriptor.root_session_id.as_deref() == Some(selector)
            };
            if matches {
                return Ok(resident);
            }
        }
        // The registry's miss is this refusal: the selector names no
        // resident the owned-session arms may reach.
        self.registry
            .resolve(selector)
            .await
            .map_err(|_| UnknownActiveSession {
                selector: selector.to_owned(),
            })
    }

    /// `complete_owned_session`: the owner stops its session worker (the
    /// TS ownership check, then `stopWorker`).
    pub(crate) async fn handle_complete_owned_session(
        self: &Arc<Self>,
        command: &DaemonCommand,
        effective_client_id: &str,
        command_id: &str,
        type_name: &str,
    ) -> (Vec<Value>, bool) {
        let DaemonCommand::CompleteOwnedSession {
            active_session_id, ..
        } = command
        else {
            return Self::owned_failure(command_id, type_name, "invalid command");
        };
        let resident = match self.resolve_retry_target(active_session_id).await {
            Ok(resident) => resident,
            Err(error) => return Self::owned_failure(command_id, type_name, &error.to_string()),
        };
        let owner = resident.descriptor.lock().await.owner_client_id.clone();
        if owner.as_deref() != Some(effective_client_id) {
            return Self::owned_failure(
                command_id,
                type_name,
                "Session is not owned by this client",
            );
        }
        // TS `stopWorker`: the owned stop tears the worker down; the
        // ephemeral schedule cancel (`cancelEphemeralWorkerScheduledJobs`)
        // rides `stop_worker` itself, keyed on the descriptor's owner. The
        // stop's durable intent persists before the worker is told, and a
        // persist failure fails the owned stop (TS throws) instead of
        // stopping an untombstoned worker.
        if let Err(error) = self.stop_worker(&resident).await {
            return Self::owned_failure(
                command_id,
                type_name,
                &format!("Failed to persist the session stop: {error:#}"),
            );
        }
        local_reply(&response_success(Some(command_id), type_name, None))
    }

    /// `promote_owned_session`: the owner clears the ownership so the
    /// session outlives its creating client (TS `promoteOwnedWorker`).
    /// The response carries the session's public summary.
    pub(crate) async fn handle_promote_owned_session(
        self: &Arc<Self>,
        command: &DaemonCommand,
        effective_client_id: &str,
        command_id: &str,
        type_name: &str,
    ) -> (Vec<Value>, bool) {
        let DaemonCommand::PromoteOwnedSession {
            active_session_id, ..
        } = command
        else {
            return Self::owned_failure(command_id, type_name, "invalid command");
        };
        let resident = match self.resolve_retry_target(active_session_id).await {
            Ok(resident) => resident,
            Err(error) => return Self::owned_failure(command_id, type_name, &error.to_string()),
        };
        if let Err(error) = self
            .promote_owned_worker(&resident, effective_client_id)
            .await
        {
            return Self::owned_failure(command_id, type_name, &error.to_string());
        }
        // The fresh public summary (TS `publicSummary`).
        let summary = self.retry_summary(&resident).await;
        local_reply(&response_success(Some(command_id), type_name, summary))
    }

    /// `retry_worker`: the supervisor's manual recovery trigger (TS
    /// supervisor arm - the worker never sees it): clear the stop
    /// markers, reconnect or relaunch the worker, and answer the
    /// session's summary (`data: null` when none can be read).
    pub(crate) async fn handle_retry_worker(
        self: &Arc<Self>,
        command: &DaemonCommand,
        effective_client_id: &str,
        command_id: &str,
        type_name: &str,
    ) -> (Vec<Value>, bool) {
        let DaemonCommand::RetryWorker {
            active_session_id, ..
        } = command
        else {
            return Self::owned_failure(command_id, type_name, "invalid command");
        };
        let resident = match self.resolve_retry_target(active_session_id).await {
            Ok(resident) => resident,
            Err(error) => return Self::owned_failure(command_id, type_name, &error.to_string()),
        };
        // The client access gate (TS `assertWorkerAccessibleToClient`): a
        // worker another client owns is invisible through this selector.
        {
            let descriptor = resident.descriptor.lock().await;
            if let Some(owner) = descriptor.owner_client_id.as_deref() {
                if owner != effective_client_id {
                    return Self::owned_failure(
                        command_id,
                        type_name,
                        &format!("Unknown active session: {active_session_id}"),
                    );
                }
            }
        }
        if self.is_stopping(&resident) {
            return Self::owned_failure(
                command_id,
                type_name,
                "Session worker is stopping; retry after it finishes",
            );
        }
        // The recovery reset (TS `retryWorkerRecovery`): the persisted stop
        // flags go first, and the intentional-stop marker and restart budget
        // clear only once that write lands. A failed persist leaves the
        // in-memory descriptor as it was, so a retry or shutdown still sees
        // the durable stop state instead of a half-reset worker.
        let last_error = {
            let mut descriptor = resident.descriptor.lock().await;
            let old_stop_requested_at = descriptor.stop_requested_at.clone();
            let old_archive_on_stop = descriptor.archive_on_stop;
            let old_consecutive_failures = descriptor.consecutive_failures;
            let old_lifecycle = descriptor.lifecycle;
            descriptor.stop_requested_at = None;
            descriptor.archive_on_stop = None;
            descriptor.consecutive_failures = 0;
            descriptor.lifecycle = DaemonWorkerLifecycle::Recovering;
            let last_error = descriptor.last_error.clone();
            if let Err(error) = persist_worker(&resident.descriptor_path, &descriptor) {
                descriptor.stop_requested_at = old_stop_requested_at;
                descriptor.archive_on_stop = old_archive_on_stop;
                descriptor.consecutive_failures = old_consecutive_failures;
                descriptor.lifecycle = old_lifecycle;
                return Self::owned_failure(
                    command_id,
                    type_name,
                    &format!("Failed to persist worker recovery: {error:#}"),
                );
            }
            last_error
        };
        resident
            .intentional_stop
            .store(false, std::sync::atomic::Ordering::SeqCst);
        resident.restart_budget.lock().await.clear();
        let connected = resident.route_state().connected;
        if connected {
            // A live worker's recovery is the marker reset itself: the
            // connection answers the lifecycle (TS `effectiveWorkerState`
            // reports a ready, connected worker as ready). A failed Ready
            // persist rolls the in-memory lifecycle back to Recovering and
            // surfaces the error so the next retry rewrites it.
            let ready = {
                let mut descriptor = resident.descriptor.lock().await;
                descriptor.lifecycle = DaemonWorkerLifecycle::Ready;
                match persist_worker(&resident.descriptor_path, &descriptor) {
                    Ok(()) => Ok(()),
                    Err(error) => {
                        descriptor.lifecycle = DaemonWorkerLifecycle::Recovering;
                        Err(error)
                    }
                }
            };
            if let Err(error) = ready {
                return Self::owned_failure(
                    command_id,
                    type_name,
                    &format!("Failed to persist worker readiness: {error:#}"),
                );
            }
        } else {
            match self.relaunch_worker(&resident).await {
                Ok(child) => {
                    self.spawn_monitor(Arc::clone(&resident), Some(child), /*adopted_pid*/ 0);
                }
                Err(error) => {
                    return Self::owned_failure(
                        command_id,
                        type_name,
                        &last_error.unwrap_or_else(|| error.to_string()),
                    );
                }
            }
        }
        let lifecycle = resident.descriptor.lock().await.lifecycle;
        if lifecycle != DaemonWorkerLifecycle::Ready {
            return Self::owned_failure(
                command_id,
                type_name,
                &last_error.unwrap_or_else(|| "Session worker recovery failed".to_string()),
            );
        }
        let summary = self.retry_summary(&resident).await;
        local_reply(&response_success(Some(command_id), type_name, summary))
    }

    /// The worker's current summary via `get_state` (`None` when the
    /// worker cannot answer - the TS arm answers `data: null` then).
    async fn retry_summary(&self, resident: &Arc<ResidentWorker>) -> Option<Value> {
        match self
            .route_command_typed(
                resident,
                "get_state",
                json!({}),
                ROUTE_TIMEOUT_MS,
                RouteAdmission::Control,
            )
            .await
        {
            Ok(response) if response.success => response.data,
            _ => None,
        }
    }

    fn owned_failure(command_id: &str, type_name: &str, error: &str) -> (Vec<Value>, bool) {
        local_reply(&response_failure(Some(command_id), type_name, error, None))
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use eukhe_types::daemon::{DaemonCommand, DaemonWorkerDescriptor, DaemonWorkerLifecycle};
    use serde_json::{json, Map};

    use crate::registry::ResidentWorker;
    use crate::supervisor::Supervisor;
    use crate::supervisor_roster::WorkerRosterDelta;

    /// One supervisor with one registered resident whose persisted identity
    /// (`s0` / `s0.jsonl`) the quarantine fence must never serve.
    async fn supervisor_with_stale_identity(dir: &std::path::Path) -> Arc<Supervisor> {
        let supervisor = Arc::new(
            Supervisor::new(crate::supervisor::SupervisorOptions {
                socket_path: dir.join("daemon.sock"),
                agent_dir: dir.join("agent"),
            })
            .expect("supervisor"),
        );
        let descriptor: DaemonWorkerDescriptor = serde_json::from_value(json!({
            "version": 2,
            "workerId": "w-a",
            "pid": 0,
            "socketPath": "/tmp/none.sock",
            "recoveryJournalPath": "/tmp/none.jsonl",
            "supervisorSocketPath": "/tmp/none.sock",
            "authenticationToken": "token-a",
            "rootActiveSessionId": "w-a",
            "rootSessionId": "s0",
            "sessionFile": dir.join("s0.jsonl").to_string_lossy(),
            "createdAt": "2026-09-30T00:00:00Z",
            "updatedAt": "2026-09-30T00:00:00Z",
            "lifecycle": "ready",
            "createCommand": { "sessionPath": dir.join("s0.jsonl").to_string_lossy() },
            "consecutiveFailures": 0,
        }))
        .expect("descriptor");
        supervisor
            .registry
            .insert(ResidentWorker::new(
                "w-a".to_string(),
                descriptor,
                dir.join("w-a.json"),
            ))
            .await;
        supervisor
    }

    /// The boot-reconciliation quarantine fences the owned-session scan:
    /// a `retry_worker`/`complete`/`promote` selector — the address OR the
    /// OLD durable id — never reaches a live-but-unreconciled worker
    /// (whose summary would name the wrong session, or whose relaunch
    /// would replay the stale persisted create path). The live word
    /// (the worker's own roster push) reconciles the identity and the
    /// scan serves again — on the reconciled identity only.
    #[tokio::test]
    async fn the_owned_session_scan_refuses_a_quarantined_identity() {
        let dir = std::env::temp_dir().join(format!("pa-own-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let supervisor = supervisor_with_stale_identity(&dir).await;
        let resident = supervisor.registry.get("w-a").await.expect("resident");

        // The quarantined boot outcome: every owned-session selector
        // refuses — the address AND the stale persisted durable id.
        resident.mark_identity_quarantined();
        assert!(
            supervisor.resolve_retry_target("w-a").await.is_err(),
            "the quarantined address never serves the owned-session arms"
        );
        assert!(
            supervisor.resolve_retry_target("s0").await.is_err(),
            "the stale persisted durable id never reaches the worker"
        );

        // The live word: the worker's own roster push (no command
        // channel involved) reconciles the identity onto sA.
        let summary = json!({
            "id": "w-a",
            "lifecycle": "live",
            "activity": "idle",
            "isSessionActive": false,
            "activeSessionId": "w-a",
            "sessionId": "sA",
            "sessionFile": dir.join("a.jsonl").to_string_lossy(),
            "sessionName": "owned",
            "cwd": dir.to_string_lossy(),
            "rlmDepth": 0,
            "runtimeKind": "top-level",
            "messageCount": 1,
            "attachedClients": 0,
            "thinkingLevel": "default",
            "workerState": "ready",
        });
        let response = supervisor
            .handle_worker_roster_delta(
                "d",
                "worker_roster_delta",
                WorkerRosterDelta {
                    worker_token: "token-a".to_string(),
                    summary,
                    removed: Vec::new(),
                    sequence: Some(1),
                    worker_instance_id: Some("i1".to_string()),
                },
            )
            .await;
        assert!(response.success, "the delta applied: {response:?}");

        // The scan serves again — the address resolves, and the OLD
        // durable id stays unresolvable (the identity moved; the stale
        // persisted id must never reach the worker again).
        let resolved = supervisor
            .resolve_retry_target("w-a")
            .await
            .expect("the address serves once reconciled");
        assert_eq!(
            resolved.descriptor.lock().await.root_session_id.as_deref(),
            Some("sA"),
            "the served identity is the reconciled one"
        );
        assert!(
            supervisor.resolve_retry_target("s0").await.is_err(),
            "the superseded durable id never resolves again"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A dropped worker connection leaves the writer channel installed, but
    /// routing already knows the connection is gone. `retry_worker` must
    /// relaunch the worker instead of reporting the stale channel ready.
    #[tokio::test]
    async fn a_disconnected_retry_relaunches_instead_of_trusting_the_installed_channel() {
        let dir = std::env::temp_dir().join(format!("pa-retry-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let supervisor = supervisor_with_stale_identity(&dir).await;
        let resident = supervisor.registry.get("w-a").await.expect("resident");
        let (cmd_tx, cmd_rx) = tokio::sync::mpsc::channel(1);
        let epoch = resident.note_connection_live();
        resident.install_command_channel(epoch, cmd_tx).await;
        resident.note_session_ready();
        resident.note_connection_lost(epoch);
        drop(cmd_rx);

        let (lines, stop) = supervisor
            .handle_retry_worker(
                &DaemonCommand::RetryWorker {
                    id: None,
                    active_session_id: "w-a".to_string(),
                    rest: Map::default(),
                },
                "client",
                "retry-1",
                "retry_worker",
            )
            .await;
        assert!(!stop);
        assert_eq!(
            lines[0].get("success"),
            Some(&json!(false)),
            "the failed relaunch surfaces its error: {lines:?}"
        );
        assert_eq!(
            resident.descriptor.lock().await.lifecycle,
            DaemonWorkerLifecycle::Recovering,
            "the failed relaunch leaves the worker recovering"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
