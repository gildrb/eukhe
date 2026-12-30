use std::collections::HashMap;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::Result;
use eukhe_types::daemon::{CompactionReason, ErrorSeverity};
use serde::{Deserialize, Serialize};
use serde_json::Map;

use crate::transport::backpressure::RouteAdmission;

pub(crate) const ABORT_GRACE_MS: u64 = 10_000;

pub(crate) const ABORT_FORWARD_TIMEOUT_MS: u64 = 5_000;

#[derive(Debug, Default)]
pub(crate) struct CompactionSupervision {
  state: Mutex<Option<InFlightCompaction>>,
  next_epoch: std::sync::atomic::AtomicU64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct InFlightCompaction {
  subject: TerminalCompaction,
  abort_epoch: u64,
  phase: AbortPhase,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AbortPhase {
  Running,
  Requested,
  Declared,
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TerminalCompaction {
  pub(crate) active_session_id: String,
  pub(crate) reason: CompactionReason,
}

impl CompactionSupervision {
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

  pub(crate) fn observe_end(&self) {
    *self.state.lock().expect("compaction supervision lock") = None;
  }

  pub(crate) fn observe_worker_gone(&self) -> Option<TerminalCompaction> {
    let mut state = self.state.lock().expect("compaction supervision lock");
    state
      .take()
      .filter(InFlightCompaction::pending)
      .map(|run| run.subject)
  }

  pub(crate) fn request_abort(&self) -> Option<u64> {
    let mut state = self.state.lock().expect("compaction supervision lock");
    state.as_mut()?.request_abort()
  }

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

pub(crate) struct TerminalCompactionJournal {
  path: PathBuf,
  latest: HashMap<String, TerminalCompactionRecord>,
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

  pub(crate) fn declare(&mut self, record: TerminalCompactionRecord) -> Result<()> {
    if record.reason == CompactionReason::Manual
      && (self.latest.contains_key(&record.active_session_id)
        || self.retryable.contains_key(&record.active_session_id))
    {
      return Ok(());
    }
    self.persist(record)
  }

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

  pub(crate) fn clear(&mut self, active_session_id: &str) -> Result<()> {
    self.remove(active_session_id)
  }

  pub(crate) fn pending(
    &mut self,
    active_session_id: &str,
  ) -> Result<Option<&TerminalCompactionRecord>> {
    if let Some(record) = self.retryable.remove(active_session_id) {
      self.persist(record)?;
    }
    Ok(self.latest.get(active_session_id))
  }

  pub(crate) fn consume(&mut self, active_session_id: &str) -> Result<()> {
    self.remove(active_session_id)
  }
}

pub(crate) fn abort_grace() -> Duration {
  Duration::from_millis(ABORT_GRACE_MS)
}

impl crate::supervisor::Supervisor {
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
    let resident = if let Ok(resident) = self.resolve_session(selector).await {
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

  fn forward_abort_compaction(
    self: &Arc<Self>,
    resident: &Arc<crate::supervisor::registry::ResidentWorker>,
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

  pub(crate) async fn watch_unresolved_compaction_abort(
    self: &Arc<Self>,
    resident: Arc<crate::supervisor::registry::ResidentWorker>,
    epoch: u64,
  ) {
    tokio::time::sleep(abort_grace()).await;
    self
      .declare_compaction_terminal(&resident, || {
        resident.compaction.declare_terminal_if_unresolved(epoch)
      })
      .await;
  }

  pub(crate) async fn declare_compaction_terminal(
    self: &Arc<Self>,
    resident: &Arc<crate::supervisor::registry::ResidentWorker>,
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
mod tests;
