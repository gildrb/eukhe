use std::collections::HashMap;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::Result;
use eukhe_types::daemon::{CompactionReason, ErrorSeverity};
use serde::{Deserialize, Serialize};
use serde_json::Map;

use crate::backpressure::RouteAdmission;

/// How long the supervisor waits for the worker's own `compaction_end`
/// after an abort before declaring the run terminal. A healthy worker
/// lands the abort race in well under a second; the grace only bounds the
/// wedged case.
pub(crate) const ABORT_GRACE_MS: u64 = 10_000;

/// How long the best-effort abort forward waits for the worker. The reply
/// never gates the client acknowledgment; this only retires the pending
/// request when the worker is merely slow rather than wedged.
pub(crate) const ABORT_FORWARD_TIMEOUT_MS: u64 = 5_000;

/// The supervisor's view of one resident session's in-flight compaction:
/// the worker's own abort slot mirrored at the plane that stays answerable
/// when the worker does not. Armed by the forwarded `compaction_start`,
/// cleared by the forwarded `compaction_end`, aborted by the
/// `abort_compaction` supervisor arm.
#[derive(Debug, Default)]
pub(crate) struct CompactionSupervision {
  state: Mutex<Option<InFlightCompaction>>,
  /// The monotonic abort-epoch source: every armed run takes a fresh
  /// epoch, so a watch task never matches a run it did not observe
  /// (slot clears must not recycle epochs).
  next_epoch: std::sync::atomic::AtomicU64,
}

/// One armed run: the wire identity of the session (as the
/// `compaction_start` frame carried it, so a synthetic end routes to the
/// same attached clients), the run's reason, and the abort bookkeeping.
#[derive(Debug, Clone, PartialEq, Eq)]
struct InFlightCompaction {
  subject: TerminalCompaction,
  /// The abort counter at the moment the arm was taken: a watch task
  /// declares terminal only for the abort it observed.
  abort_epoch: u64,
  phase: AbortPhase,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AbortPhase {
  Running,
  Requested,
  /// The supervisor already declared this run terminal (the synthetic
  /// end went out); a late real end must not redeclare.
  Declared,
  /// The run is the empty-slot fallback's synthetic stand-in, armed
  /// before its real `compaction_start` was ever observed: a start
  /// frame that arrives while this run holds a pending abort reveals
  /// the very run that abort targeted, so the abort carries onto it.
  Fallback,
}

impl InFlightCompaction {
  fn request_abort(&mut self) -> Option<u64> {
    match self.phase {
      AbortPhase::Declared => return None,
      AbortPhase::Running => self.phase = AbortPhase::Requested,
      AbortPhase::Requested | AbortPhase::Fallback => {}
    }
    Some(self.abort_epoch)
  }

  fn pending(&self) -> bool {
    matches!(self.phase, AbortPhase::Requested | AbortPhase::Fallback)
  }
}

/// The terminal declaration returned to the watch task: everything the
/// synthetic `compaction_end` and the journal record need.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TerminalCompaction {
  pub(crate) active_session_id: String,
  pub(crate) reason: CompactionReason,
}

impl CompactionSupervision {
  /// A `compaction_start` frame flowed through: arm the slot. A stale
  /// slot from a run that never settled is replaced — the new run owns
  /// the newest abort, like the worker's own slot replacement. One
  /// pending abort survives the replacement: the fallback's synthetic
  /// run stands in for a run whose start frame was delayed past the
  /// abort (a wedged worker's stalled output), so when that frame
  /// finally arrives it reveals the very run the abort targeted —
  /// the abort carries onto the newly armed run and the returned
  /// epoch is the one a watcher must declare against. Every other
  /// replacement arms un-aborted (a fresh run is a fresh subject).
  pub(crate) fn arm(&self, active_session_id: &str, reason: CompactionReason) -> Option<u64> {
    let epoch = self
      .next_epoch
      .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    let mut state = self.state.lock().expect("compaction supervision lock");
    let carry = state
      .as_ref()
      .is_some_and(|run| run.phase == AbortPhase::Fallback);
    *state = Some(InFlightCompaction {
      subject: TerminalCompaction {
        active_session_id: active_session_id.to_string(),
        reason,
      },
      abort_epoch: epoch,
      phase: if carry {
        AbortPhase::Requested
      } else {
        AbortPhase::Running
      },
    });
    carry.then_some(epoch)
  }

  /// Arm the fallback run of an abort that found no observed run and no
  /// answering worker (the empty-slot wedge: a supervisor restart or a
  /// dropped run while the client still holds a loader). A live run that
  /// armed during the probe wait is never stomped — the abort lands on
  /// it instead; a terminal leftover yields no fallback (that run was
  /// already declared). The fallback's reason is `manual` — the abort is
  /// user-initiated and a manual record replays no durable row — and the
  /// abort is already requested. The run is synthetic: a delayed
  /// `compaction_start` for the wedged run replaces it and carries the
  /// abort onto the real run (`arm`). Returns the epoch to watch, or
  /// `None`.
  pub(crate) fn arm_aborted_fallback(&self, active_session_id: &str) -> Option<u64> {
    let mut state = self.state.lock().expect("compaction supervision lock");
    let run = state.get_or_insert_with(|| InFlightCompaction {
      subject: TerminalCompaction {
        active_session_id: active_session_id.to_string(),
        reason: CompactionReason::Manual,
      },
      abort_epoch: self
        .next_epoch
        .fetch_add(1, std::sync::atomic::Ordering::SeqCst),
      phase: AbortPhase::Fallback,
    });
    run.request_abort()
  }

  /// A `compaction_end` frame flowed through: the run settled on its
  /// own (real abort, skip, failure, or success) — the supervisor has
  /// nothing terminal to declare.
  pub(crate) fn observe_end(&self) {
    *self.state.lock().expect("compaction supervision lock") = None;
  }

  /// The worker connection ended: a run without an abort request dies
  /// with the worker and rides the normal recovery flow; a run with a
  /// pending abort is declared terminal immediately — the worker can
  /// never land its own end now, and the declaration must be durable
  /// before the relaunch replays the create.
  pub(crate) fn observe_worker_gone(&self) -> Option<TerminalCompaction> {
    let mut state = self.state.lock().expect("compaction supervision lock");
    state
      .take()
      .filter(InFlightCompaction::pending)
      .map(|run| run.subject)
  }

  /// An `abort_compaction` landed at the supervisor: mark the armed run
  /// and return the epoch the watch task declares against. No armed run
  /// means nothing to supervise — the TS abort is a silent no-op then.
  pub(crate) fn request_abort(&self) -> Option<u64> {
    let mut state = self.state.lock().expect("compaction supervision lock");
    state.as_mut()?.request_abort()
  }

  /// Declare the run terminal when the abort this watch task observed
  /// never resolved: still armed, still abort-requested at that epoch.
  /// Returns the declaration for the synthetic end and the journal, or
  /// `None` when the run settled (or a newer run/abort owns the slot).
  pub(crate) fn declare_terminal_if_unresolved(&self, epoch: u64) -> Option<TerminalCompaction> {
    let mut state = self.state.lock().expect("compaction supervision lock");
    let run = state.as_mut()?;
    if run.abort_epoch != epoch || !run.pending() {
      return None;
    }
    run.phase = AbortPhase::Declared;
    Some(run.subject.clone())
  }
}

/// One persisted terminal compaction: the supervisor's durable record of a
/// run it declared aborted (its own journal, never the worker's session
/// file — the worker owns that surface and a wedged worker cannot append).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TerminalCompactionRecord {
  pub(crate) version: u32,
  pub(crate) r#type: String,
  pub(crate) active_session_id: String,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub(crate) session_file: Option<String>,
  pub(crate) reason: CompactionReason,
  pub(crate) declared_at: String,
}

/// The terminal-compaction journal: one append-only JSONL next to the
/// worker descriptors, latest record per session. Declared records feed
/// the replacement-worker create replay until they are consumed; a
/// `compaction_end` that did land clears them.
pub(crate) struct TerminalCompactionJournal {
  path: PathBuf,
  latest: HashMap<String, TerminalCompactionRecord>,
  /// Declarations whose durable write failed, kept retryable in
  /// memory: the replacement replay retries them at the point the
  /// record is needed instead of the disclosure silently degrading.
  /// A settled end drops them like a pending record.
  retryable: HashMap<String, TerminalCompactionRecord>,
}

const TERMINAL_COMPACTION_RECORD_TYPE: &str = "terminal_compaction";

impl TerminalCompactionJournal {
  pub(crate) fn open(path: &Path) -> Result<Self> {
    if let Some(parent) = path.parent() {
      std::fs::create_dir_all(parent)?;
    }
    Ok(TerminalCompactionJournal {
      latest: Self::load(path),
      retryable: HashMap::new(),
      path: path.to_path_buf(),
    })
  }

  fn load(path: &Path) -> HashMap<String, TerminalCompactionRecord> {
    let Ok(content) = std::fs::read_to_string(path) else {
      return HashMap::new();
    };
    let mut latest = HashMap::new();
    for line in content.lines() {
      let Ok(record) = serde_json::from_str::<TerminalCompactionRecord>(line) else {
        continue;
      };
      latest.insert(record.active_session_id.clone(), record);
    }
    latest
  }

  /// Record the terminal declaration (durable before the synthetic end
  /// goes out, so a supervisor crash between the two still leaves the
  /// state on disk). A failed durable write does not lose the
  /// declaration: the record stays retryable in memory for the next
  /// replacement replay, which retries it at the point the record is
  /// needed. A manual declaration never displaces a pending record —
  /// a manual run replays no durable row (the create replay persists
  /// nothing for it), so letting it overwrite would trade the wedged
  /// auto run's still-unconsumed disclosure for an inert record (the
  /// empty-slot fallback after a supervisor restart is exactly that
  /// case); a successful write also retires any retryable
  /// predecessor, which the newest declaration supersedes.
  pub(crate) fn declare(&mut self, record: TerminalCompactionRecord) -> Result<()> {
    if record.reason == CompactionReason::Manual
      && (self.latest.contains_key(&record.active_session_id)
        || self.retryable.contains_key(&record.active_session_id))
    {
      return Ok(());
    }
    self.persist(record)
  }

  /// First attempt and replay take the same durable-write path. The
  /// manual displacement rule applies only to new declarations.
  fn persist(&mut self, record: TerminalCompactionRecord) -> Result<()> {
    let session = record.active_session_id.clone();
    let durable = crate::journal::append_record(&self.path, &serde_json::to_value(&record)?);
    if let Err(error) = durable {
      self.retryable.insert(session, record);
      return Err(error);
    }
    self.retryable.remove(&session);
    self.latest.insert(session, record);
    Ok(())
  }

  /// Drop a session's record and rewrite the journal. The in-memory row
  /// goes only after the rewrite landed, so a failed rewrite stays
  /// retryable and memory never diverges from disk.
  fn remove(&mut self, active_session_id: &str) -> Result<()> {
    self.retryable.remove(active_session_id);
    if !self.latest.contains_key(active_session_id) {
      return Ok(());
    }
    let records = self
      .latest
      .values()
      .filter(|record| record.active_session_id != active_session_id)
      .map(serde_json::to_value)
      .collect::<std::result::Result<Vec<_>, _>>()?;
    crate::journal::rewrite_records(&self.path, &records, crate::journal::Finalize::Synced)?;
    self.latest.remove(active_session_id);
    Ok(())
  }

  /// The run settled after all (`compaction_end` landed): drop the
  /// record so a later replacement never replays a stale abort.
  pub(crate) fn clear(&mut self, active_session_id: &str) -> Result<()> {
    self.remove(active_session_id)
  }

  /// The unconsumed declaration for a session, if one is pending: the
  /// replacement worker's create replay carries it so the rebuilt
  /// transcript discloses the abort. A declaration whose durable
  /// write failed is retried here first — the replay is the point the
  /// record is needed — and stays retryable for a later replacement
  /// when the storage is still failing.
  pub(crate) fn pending(
    &mut self,
    active_session_id: &str,
  ) -> Result<Option<&TerminalCompactionRecord>> {
    if let Some(record) = self.retryable.remove(active_session_id) {
      self.persist(record)?;
    }
    Ok(self.latest.get(active_session_id))
  }

  /// The create replay carried the record: it is consumed and never
  /// replays again (the journal stays bounded by live declarations).
  pub(crate) fn consume(&mut self, active_session_id: &str) -> Result<()> {
    self.remove(active_session_id)
  }
}

/// The grace window as a `Duration` (the watch task's sleep).
pub(crate) fn abort_grace() -> Duration {
  Duration::from_millis(ABORT_GRACE_MS)
}

impl crate::supervisor::Supervisor {
  /// The `abort_compaction` supervisor arm (this lane's wedged-compaction
  /// fix). The acknowledgment is immediate — the TS daemon-mode
  /// `abortCompaction` is an in-process call that always replies success,
  /// and the supervisor/worker split must not regress that into the
  /// worker's 30s route timeout when the worker is the thing that
  /// wedged. The abort still forwards best-effort so a healthy worker
  /// aborts its own run and emits the real `compaction_end`; a run that
  /// stays armed past the grace window gets the supervisor's terminal
  /// declaration instead. An abort with no observed run probes the
  /// forward: an answering worker is the TS silent no-op, an unanswering
  /// one gets a fallback run so the client's loader still resolves.
  /// A selector superseded by a worker replacement rebinds to the
  /// session's current resident first (the stale-id rebind the generic
  /// route applies to every client command — table-fast, so the
  /// immediate acknowledgment holds).
  pub(crate) async fn handle_abort_compaction(
    self: &Arc<Self>,
    command: &eukhe_types::daemon::DaemonCommand,
    client_id: &str,
    attached: &Arc<crate::supervisor::subscribers::ClientSubscriptions>,
    command_id: &str,
    type_name: &str,
  ) -> (Vec<serde_json::Value>, bool) {
    let fail = |message: &str| {
      let response = crate::protocol::response_failure(Some(command_id), type_name, message, None);
      (vec![crate::protocol::response_line(&response)], false)
    };
    let Some(selector) = command.active_session_id() else {
      return fail(&format!(
        "Supervisor cannot route daemon command: {type_name}"
      ));
    };
    let resident = if let Ok(resident) = self.registry.resolve(selector).await {
      resident
    } else if let Some(resident) = self.binding_target(selector).await {
      self.rebind_connection(selector, &resident, attached).await;
      resident
    } else {
      return fail(&format!("Unknown active session: {selector}"));
    };
    let watch_epoch = resident.compaction.request_abort();
    let forward = self.forward_abort_compaction(&resident, command, client_id);
    let supervisor = Arc::clone(self);
    tokio::spawn(async move {
      let epoch = if let Some(epoch) = watch_epoch {
        tokio::spawn(forward);
        epoch
      } else {
        if forward.await {
          return;
        }
        let active_session_id = resident
          .descriptor
          .lock()
          .await
          .root_active_session_id
          .clone();
        let Some(epoch) = resident.compaction.arm_aborted_fallback(&active_session_id) else {
          return;
        };
        epoch
      };
      supervisor
        .watch_unresolved_compaction_abort(resident, epoch)
        .await;
    });
    (
      vec![crate::protocol::response_line(
        &crate::protocol::response_success(Some(command_id), type_name, None),
      )],
      false,
    )
  }

  /// Forward the abort to the worker without gating the acknowledgment:
  /// a healthy worker aborts its run and emits the real `compaction_end`
  /// (which clears the token through the forwarded-events hook); a
  /// wedged worker never answers and the bounded timeout retires the
  /// pending request. Only a successful reply settles the empty-slot
  /// probe; serialization, routing and worker failures all need fallback.
  fn forward_abort_compaction(
    self: &Arc<Self>,
    resident: &Arc<crate::registry::ResidentWorker>,
    command: &eukhe_types::daemon::DaemonCommand,
    client_id: &str,
  ) -> impl Future<Output = bool> + Send {
    let payload = crate::supervisor::client_command_payload(command, client_id)
      .ok()
      .map(|(_type_name, payload)| payload);
    let supervisor = Arc::clone(self);
    let resident = Arc::clone(resident);
    async move {
      let Some(payload) = payload else {
        return false;
      };
      supervisor
        .route_command_typed(
          &resident,
          "abort_compaction",
          payload,
          ABORT_FORWARD_TIMEOUT_MS,
          RouteAdmission::Control,
        )
        .await
        .is_ok_and(|response| response.success)
    }
  }

  /// The grace-window watch over an abort the token still holds armed:
  /// when the worker never lands its own `compaction_end`, declare the
  /// run terminal. One declaration per abort epoch.
  pub(crate) async fn watch_unresolved_compaction_abort(
    self: &Arc<Self>,
    resident: Arc<crate::registry::ResidentWorker>,
    epoch: u64,
  ) {
    tokio::time::sleep(abort_grace()).await;
    self
      .declare_compaction_terminal(&resident, || {
        resident.compaction.declare_terminal_if_unresolved(epoch)
      })
      .await;
  }

  /// Land one terminal declaration: the durable record in the
  /// supervisor's journal (before the broadcast, so a supervisor crash
  /// between the two still leaves the state on disk for the
  /// replacement), the adoption count, and the synthetic aborted
  /// `compaction_end` broadcast that clears every attached loader. A
  /// failed durable write does not gate the broadcast — resolving the
  /// attached loaders is the abort's contract regardless of storage —
  /// the record stays retryable and the next replacement replay
  /// retries it at the point it is needed.
  ///
  /// `take` claims the token's declaration and runs UNDER the journal
  /// lock, so a real `compaction_end` landing concurrently either
  /// empties the token first (nothing is taken, nothing written) or
  /// clears the just-written record right after — a stale record can
  /// never survive a run that actually settled.
  pub(crate) async fn declare_compaction_terminal(
    self: &Arc<Self>,
    resident: &Arc<crate::registry::ResidentWorker>,
    take: impl FnOnce() -> Option<TerminalCompaction>,
  ) {
    let session_file = resident.descriptor.lock().await.session_file.clone();
    let declared = crate::util::now_iso();
    let terminal = {
      let mut journal = self
        .compaction_journal
        .lock()
        .expect("compaction journal lock");
      let Some(terminal) = take() else {
        return;
      };
      let record = TerminalCompactionRecord {
        version: 1,
        r#type: TERMINAL_COMPACTION_RECORD_TYPE.to_string(),
        active_session_id: terminal.active_session_id.clone(),
        session_file,
        reason: terminal.reason,
        declared_at: declared.clone(),
      };
      if let Err(error) = journal.declare(record) {
        self.log_line(&format!(
                    "terminal compaction journal declare failed for {} (kept retryable for the replacement replay): {error:#}",
                    terminal.active_session_id
                ));
      }
      terminal
    };
    let error_severity =
      (terminal.reason == CompactionReason::Manual).then_some(ErrorSeverity::Error);
    let event = crate::compaction::compaction_end_unsuccessful(
      terminal.reason,
      true,
      None,
      error_severity,
      None,
    );
    (serde_json::to_vec(&eukhe_types::daemon::DaemonOutbound::SessionEvent {
      active_session_id: terminal.active_session_id.clone(),
      event,
      meta: None,
      rest: Map::default(),
    }))
    .map_or_else(
      |error| {
        self.log_line(&format!(
          "the synthetic compaction end for {} does not serialize: {error}",
          terminal.active_session_id
        ));
      },
      |frame| {
        self.publish_session_line(
          &terminal.active_session_id,
          &crate::supervisor::subscribers::event_line(frame),
        );
      },
    );
    self.log_line(&format!(
      "declared terminal aborted compaction for {} (reason {}, declared {declared})",
      terminal.active_session_id,
      terminal.reason.as_str()
    ));
  }
}

#[cfg(test)]
#[path = "compaction_supervision_tests.rs"]
mod tests;
