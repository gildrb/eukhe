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
    match serde_json::to_vec(&eukhe_types::daemon::DaemonOutbound::SessionEvent {
      active_session_id: terminal.active_session_id.clone(),
      event,
      meta: None,
      rest: Map::default(),
    }) {
      Ok(frame) => self.publish_session_line(
        &terminal.active_session_id,
        &crate::supervisor::subscribers::event_line(frame),
      ),
      Err(error) => self.log_line(&format!(
        "the synthetic compaction end for {} does not serialize: {error}",
        terminal.active_session_id
      )),
    }
    self.log_line(&format!(
      "declared terminal aborted compaction for {} (reason {}, declared {declared})",
      terminal.active_session_id,
      terminal.reason.as_str()
    ));
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  fn supervision_with_run(reason: CompactionReason) -> CompactionSupervision {
    let supervision = CompactionSupervision::default();
    supervision.arm("session-a", reason);
    supervision
  }

  #[test]
  fn armed_run_settles_on_its_own_end() {
    let supervision = supervision_with_run(CompactionReason::Manual);
    let epoch = supervision.request_abort().expect("armed run");
    supervision.observe_end();
    assert_eq!(supervision.declare_terminal_if_unresolved(epoch), None);
  }

  #[test]
  fn unresolved_abort_declares_terminal() {
    let supervision = supervision_with_run(CompactionReason::Threshold);
    let epoch = supervision.request_abort().expect("armed run");
    assert_eq!(
      supervision.declare_terminal_if_unresolved(epoch),
      Some(TerminalCompaction {
        active_session_id: "session-a".to_string(),
        reason: CompactionReason::Threshold,
      })
    );
    assert_eq!(supervision.declare_terminal_if_unresolved(epoch), None);
  }

  #[test]
  fn a_newer_run_escapes_an_older_watch() {
    let supervision = supervision_with_run(CompactionReason::Manual);
    let first = supervision.request_abort().expect("armed run");
    supervision.arm("session-a", CompactionReason::Threshold);
    let second = supervision.request_abort().expect("re-armed run");
    assert_ne!(first, second);
    assert_eq!(supervision.declare_terminal_if_unresolved(first), None);
    assert_eq!(
      supervision
        .declare_terminal_if_unresolved(second)
        .map(|declared| declared.reason),
      Some(CompactionReason::Threshold)
    );
  }

  #[test]
  fn abort_without_a_run_supervises_nothing() {
    let supervision = CompactionSupervision::default();
    assert_eq!(supervision.request_abort(), None);
  }

  #[test]
  fn worker_gone_declares_only_aborted_runs() {
    let plain = supervision_with_run(CompactionReason::Manual);
    assert_eq!(plain.observe_worker_gone(), None);
    assert_eq!(plain.request_abort(), None, "the slot cleared");

    let aborted = supervision_with_run(CompactionReason::Manual);
    let epoch = aborted.request_abort().expect("armed run");
    assert_eq!(
      aborted
        .observe_worker_gone()
        .map(|declared| declared.active_session_id),
      Some("session-a".to_string())
    );
    assert_eq!(
      aborted.declare_terminal_if_unresolved(epoch),
      None,
      "the watch never redeclares a worker-gone declaration"
    );
  }

  #[test]
  fn fallback_arm_is_abort_requested_manual() {
    let supervision = CompactionSupervision::default();
    let epoch = supervision
      .arm_aborted_fallback("session-a")
      .expect("empty slot arms");
    assert_eq!(
      supervision.declare_terminal_if_unresolved(epoch),
      Some(TerminalCompaction {
        active_session_id: "session-a".to_string(),
        reason: CompactionReason::Manual,
      })
    );
  }

  #[test]
  fn fallback_arm_respects_a_live_run() {
    let supervision = supervision_with_run(CompactionReason::Threshold);
    let epoch = supervision
      .arm_aborted_fallback("session-a")
      .expect("live run takes the abort");
    assert_eq!(
      supervision
        .declare_terminal_if_unresolved(epoch)
        .map(|declared| declared.reason),
      Some(CompactionReason::Threshold)
    );
    assert_eq!(
      supervision.arm_aborted_fallback("session-a"),
      None,
      "a terminal leftover arms nothing"
    );
  }

  #[test]
  fn a_delayed_start_frame_carries_the_fallback_abort() {
    let supervision = CompactionSupervision::default();
    let fallback_epoch = supervision
      .arm_aborted_fallback("session-a")
      .expect("empty slot arms");
    let carried = supervision
      .arm("session-a", CompactionReason::Threshold)
      .expect("the pending fallback abort carries");
    assert_ne!(fallback_epoch, carried);
    assert_eq!(
      supervision.declare_terminal_if_unresolved(fallback_epoch),
      None,
      "the old watcher never matches again"
    );
    assert_eq!(
      supervision.declare_terminal_if_unresolved(carried),
      Some(TerminalCompaction {
        active_session_id: "session-a".to_string(),
        reason: CompactionReason::Threshold,
      })
    );
  }

  #[test]
  fn a_normal_replacement_arms_unaborted() {
    let supervision = supervision_with_run(CompactionReason::Manual);
    let aborted = supervision.request_abort().expect("armed run");
    assert_eq!(
      supervision.arm("session-a", CompactionReason::Threshold),
      None
    );
    assert_eq!(
      supervision.declare_terminal_if_unresolved(aborted),
      None,
      "the old watcher never matches the fresh run"
    );
    let fresh = supervision.request_abort().expect("re-armed run");
    assert_ne!(aborted, fresh);
    assert_eq!(
      supervision
        .declare_terminal_if_unresolved(fresh)
        .map(|declared| declared.reason),
      Some(CompactionReason::Threshold)
    );
  }

  #[test]
  fn epochs_stay_monotonic_across_clears() {
    let supervision = supervision_with_run(CompactionReason::Manual);
    let first = supervision.request_abort().expect("armed run");
    supervision.observe_end();
    supervision.arm("session-a", CompactionReason::Manual);
    let second = supervision.request_abort().expect("re-armed run");
    assert_ne!(first, second);
    assert_eq!(supervision.declare_terminal_if_unresolved(first), None);
  }

  #[test]
  fn journal_survives_restart_until_consumed_or_cleared() {
    let dir = std::env::temp_dir().join(format!("pa-comp-sup-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("compaction-supervision.jsonl");
    {
      let mut journal = TerminalCompactionJournal::open(&path).unwrap();
      journal
        .declare(TerminalCompactionRecord {
          version: 1,
          r#type: TERMINAL_COMPACTION_RECORD_TYPE.to_string(),
          active_session_id: "session-a".to_string(),
          session_file: Some("/sessions/a.jsonl".to_string()),
          reason: CompactionReason::Threshold,
          declared_at: "2026-09-23T00:00:00Z".to_string(),
        })
        .unwrap();
      let pending = journal
        .pending("session-a")
        .unwrap()
        .expect("declared record");
      assert_eq!(pending.reason, CompactionReason::Threshold);
    }
    {
      let mut journal = TerminalCompactionJournal::open(&path).unwrap();
      assert!(journal.pending("session-a").unwrap().is_some());
      journal.consume("session-a").unwrap();
      assert_eq!(journal.pending("session-a").unwrap(), None, "consumed");
    }
    {
      let mut journal = TerminalCompactionJournal::open(&path).unwrap();
      assert_eq!(journal.pending("session-a").unwrap(), None);
    }
    {
      let mut journal = TerminalCompactionJournal::open(&path).unwrap();
      journal
        .declare(TerminalCompactionRecord {
          version: 1,
          r#type: TERMINAL_COMPACTION_RECORD_TYPE.to_string(),
          active_session_id: "session-b".to_string(),
          session_file: None,
          reason: CompactionReason::Manual,
          declared_at: "2026-09-23T00:00:01Z".to_string(),
        })
        .unwrap();
      journal.clear("session-b").unwrap();
      let mut reopened = TerminalCompactionJournal::open(&path).unwrap();
      assert_eq!(reopened.pending("session-b").unwrap(), None);
    }
  }

  #[test]
  fn a_manual_declaration_never_displaces_a_pending_record() {
    let dir = std::env::temp_dir().join(format!("pa-comp-sup-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("compaction-supervision.jsonl");
    let record = |reason: CompactionReason| TerminalCompactionRecord {
      version: 1,
      r#type: TERMINAL_COMPACTION_RECORD_TYPE.to_string(),
      active_session_id: "session-a".to_string(),
      session_file: Some("/sessions/a.jsonl".to_string()),
      reason,
      declared_at: "2026-09-23T00:00:00Z".to_string(),
    };

    let mut journal = TerminalCompactionJournal::open(&path).unwrap();
    journal
      .declare(record(CompactionReason::Threshold))
      .unwrap();
    journal.declare(record(CompactionReason::Manual)).unwrap();
    assert_eq!(
      journal.pending("session-a").unwrap().expect("kept").reason,
      CompactionReason::Threshold
    );
    let on_disk = std::fs::read_to_string(&path).unwrap();
    assert!(on_disk.contains("\"threshold\""));
    assert!(!on_disk.contains("\"manual\""));

    let path2 = dir.join("compaction-supervision-2.jsonl");
    let mut failing = TerminalCompactionJournal::open(&path2).unwrap();
    std::fs::create_dir_all(&path2).unwrap();
    assert!(failing
      .declare(record(CompactionReason::Threshold))
      .is_err());
    failing.declare(record(CompactionReason::Manual)).unwrap();
    assert!(
      failing.pending("session-a").is_err(),
      "the threshold retry still fails"
    );
    std::fs::remove_dir(&path2).unwrap();
    let pending = failing.pending("session-a").unwrap().expect("retried");
    assert_eq!(
      pending.reason,
      CompactionReason::Threshold,
      "the manual record never landed"
    );
    failing.declare(record(CompactionReason::Overflow)).unwrap();
    assert_eq!(
      failing
        .pending("session-a")
        .unwrap()
        .expect("overflow record")
        .reason,
      CompactionReason::Overflow,
      "a fresh auto declaration supersedes the retryable predecessor"
    );
    let _ = std::fs::remove_dir_all(&dir);
  }

  #[test]
  fn a_failed_durable_write_stays_retryable_until_the_replay() {
    let dir = std::env::temp_dir().join(format!("pa-comp-sup-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("compaction-supervision.jsonl");
    let record = || TerminalCompactionRecord {
      version: 1,
      r#type: TERMINAL_COMPACTION_RECORD_TYPE.to_string(),
      active_session_id: "session-a".to_string(),
      session_file: Some("/sessions/a.jsonl".to_string()),
      reason: CompactionReason::Threshold,
      declared_at: "2026-09-23T00:00:00Z".to_string(),
    };
    let mut failing = TerminalCompactionJournal::open(&path).unwrap();
    std::fs::create_dir_all(&path).unwrap();
    assert!(failing.declare(record()).is_err());
    assert!(
      failing.pending("session-a").is_err(),
      "the retry failed too"
    );
    std::fs::remove_dir(&path).unwrap();
    let pending = failing.pending("session-a").unwrap().expect("retried");
    assert_eq!(pending.reason, CompactionReason::Threshold);
    let reloaded = TerminalCompactionJournal::open(&path).unwrap();
    assert!(reloaded.latest.contains_key("session-a"));

    let path2 = dir.join("compaction-supervision-2.jsonl");
    let mut journal = TerminalCompactionJournal::open(&path2).unwrap();
    std::fs::create_dir_all(&path2).unwrap();
    assert!(journal.declare(record()).is_err());
    journal.clear("session-a").unwrap();
    std::fs::remove_dir(&path2).unwrap();
    assert!(
      journal.pending("session-a").unwrap().is_none(),
      "the cleared record never reappears"
    );
    let _ = std::fs::remove_dir_all(&dir);
  }
}
