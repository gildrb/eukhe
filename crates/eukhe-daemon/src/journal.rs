use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};

pub(crate) const RECOVERY_JOURNAL_SUFFIX: &str = ".recovery.jsonl";

/// The suffix of a worker's process group journal
/// (`eukhe_types::platform::group_journal`).
const GROUP_JOURNAL_SUFFIX: &str = ".groups.jsonl";

/// The worker's process group journal, beside its recovery journal: the
/// worker writes it, its supervisor reaps it once the worker is gone.
pub(crate) fn group_journal_path(recovery_journal: &Path) -> PathBuf {
  let name = recovery_journal
    .file_name()
    .map_or_default(|name| name.to_string_lossy().into_owned());
  let stem = name.strip_suffix(RECOVERY_JOURNAL_SUFFIX).unwrap_or(&name);
  recovery_journal.with_file_name(format!("{stem}{GROUP_JOURNAL_SUFFIX}"))
}

pub(crate) fn append_record(path: &Path, record: &Value) -> Result<()> {
  if let Some(parent) = path.parent() {
    fs::create_dir_all(parent).with_context(|| format!("create {}", parent.display()))?;
  }
  let mut file = OpenOptions::new()
    .create(true)
    .append(true)
    .open(path)
    .with_context(|| format!("open journal {}", path.display()))?;
  let mut line = serde_json::to_string(record)?;
  line.push('\n');
  file.write_all(line.as_bytes())?;
  eukhe_core::platform::fsync(&file)?;
  Ok(())
}

/// Whether the temp journal's data rides a full sync before the rename
/// onto its path: each variant is the sync class its TS counterpart (or
/// Rust-native owner) carries.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Finalize {
  /// Temp file synced before the rename (TS `writeFileAtomicSync` with
  /// `fsync: true`; the Rust-native terminal-compaction journal keeps
  /// the same belt).
  Synced,
  /// Rename with an UNSYNCED temp (TS
  /// `worker-recovery-journal.ts` compact: `writeFileSync` + plain
  /// `renameSync` — no temp fsync): the OS carries the temp
  /// data to the rename. Durability is owned by the append path — the
  /// compacted form holds only records the append path already made
  /// durable, so a lost compact falls back to the append-only history,
  /// which replays identically.
  Bare,
}

pub(crate) fn rewrite_records(path: &Path, records: &[Value], finalize: Finalize) -> Result<()> {
  let temp = path.with_extension(format!("jsonl.tmp-{}", std::process::id()));
  {
    let file = File::create(&temp).with_context(|| format!("create {}", temp.display()))?;
    let mut writer = BufWriter::new(file);
    for record in records {
      let mut line = serde_json::to_string(record)?;
      line.push('\n');
      writer.write_all(line.as_bytes())?;
    }
    writer.flush()?;
    if !matches!(finalize, Finalize::Bare) {
      writer.get_ref().sync_all()?;
    }
  }
  fs::rename(&temp, path).with_context(|| format!("persist {}", path.display()))?;
  Ok(())
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct WorkerRecoveryRecord {
  pub active_session_id: String,
  pub session_id: String,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub session_file: Option<String>,
  pub busy: bool,
  pub operation: String,
  pub recorded_at: String,
  /// Why the worker gave the session up, when it did.
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub failure: Option<WorkerFailure>,
}

/// Why a worker gave its session up: the typed cause the supervisor reads
/// from the journal when the worker exits, and reports while it revives
/// the session.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, thiserror::Error)]
#[serde(
  tag = "kind",
  rename_all = "camelCase",
  rename_all_fields = "camelCase"
)]
pub enum WorkerFailure {
  /// The durable Harness failed (a Storage error closed its Session).
  /// The revival reopens the session from Storage, where its run and
  /// queued inputs survive.
  #[error("durable session failed: {error}")]
  HarnessFailed { error: String },
}

fn parse_worker_records(path: &Path) -> HashMap<String, WorkerRecoveryRecord> {
  let mut latest = HashMap::new();
  let Ok(content) = fs::read_to_string(path) else {
    return latest;
  };
  for line in content.lines() {
    if line.is_empty() {
      continue;
    }
    let Ok(record) = serde_json::from_str::<WorkerRecoveryRecord>(line) else {
      continue;
    };
    latest.insert(record.active_session_id.clone(), record);
  }
  latest
}

/// Port of `WorkerRecoveryJournal`: latest busy/operation per active session
/// (the durable session resumes its own queue; no queue snapshot rides here).
pub struct WorkerRecoveryJournal {
  path: std::path::PathBuf,
  latest: HashMap<String, WorkerRecoveryRecord>,
}

impl WorkerRecoveryJournal {
  /// Open the worker journal at `path`, creating its parent directory
  /// when needed.
  ///
  /// # Errors
  ///
  /// Returns an error when the parent directory cannot be created.
  pub fn open(path: &Path) -> Result<Self> {
    if let Some(parent) = path.parent() {
      fs::create_dir_all(parent)?;
    }
    Ok(WorkerRecoveryJournal {
      path: path.to_path_buf(),
      latest: parse_worker_records(path),
    })
  }

  /// Read the latest worker record per active session straight from a
  /// journal file.
  ///
  /// # Errors
  ///
  /// Never errors: a missing or unreadable journal reads as an empty
  /// set (the `Result` wrapper keeps the reading seam uniform).
  pub fn read_latest(path: &Path) -> Result<Vec<WorkerRecoveryRecord>> {
    Ok(parse_worker_records(path).into_values().collect())
  }

  /// Does the journal prove live work at the worker's last exit? A plain
  /// supervisor startup adopts a dead worker only when this holds (a
  /// restart must not mass-revive historical sessions): a latest `busy`
  /// record marks an in-flight turn or an admitted-but-undelivered
  /// prompt/queue lane. An unreadable journal proves nothing —
  /// uncertainty must not revive a session.
  #[must_use]
  pub fn read_interrupted(path: &Path) -> bool {
    parse_worker_records(path)
      .values()
      .any(|record| record.busy)
  }

  /// The newest `busy` record's `recorded_at`, when the journal proves
  /// live work: the timestamp the boot-revival gate ages the evidence
  /// against (an old busy record is residue of an era that already
  /// ended, not interrupted work this boot must heal). A journal with
  /// no busy record answers `None`.
  #[must_use]
  pub fn latest_busy_recorded_at(path: &Path) -> Option<String> {
    parse_worker_records(path)
      .into_values()
      .filter(|record| record.busy)
      .map(|record| record.recorded_at)
      .max()
  }

  fn busy_records(&self) -> Vec<WorkerRecoveryRecord> {
    self
      .latest
      .values()
      .filter(|record| record.busy)
      .cloned()
      .collect()
  }

  /// Settle every busy session to idle with `operation` (the give-up
  /// belt): a supervisor that gave up on a worker records the verdict
  /// in the same journal a later boot would read as revival evidence —
  /// stale busy evidence must not outlive the give-up that superseded
  /// it, or every boot re-storms the slot the cap already condemned.
  ///
  /// # Errors
  ///
  /// Returns an error when the journal cannot be opened or a settle
  /// record cannot be appended.
  pub fn settle_busy_records(path: &Path, operation: &str) -> Result<()> {
    let mut journal = Self::open(path)?;
    for record in journal.busy_records() {
      journal.record(
        &record.active_session_id,
        &record.session_id,
        record.session_file.as_deref(),
        false,
        operation,
      )?;
    }
    Ok(())
  }

  /// Record the latest busy/operation state for an active session; an
  /// unchanged record is skipped.
  ///
  /// # Errors
  ///
  /// Returns an error when the record cannot be serialized or appended,
  /// or when the all-idle compaction fails.
  pub fn record(
    &mut self,
    active_session_id: &str,
    session_id: &str,
    session_file: Option<&str>,
    busy: bool,
    operation: &str,
  ) -> Result<()> {
    self.land(WorkerRecoveryRecord {
      active_session_id: active_session_id.to_string(),
      session_id: session_id.to_string(),
      session_file: session_file.map(str::to_string),
      busy,
      operation: operation.to_string(),
      recorded_at: crate::util::now_iso(),
      failure: None,
    })
  }

  /// Record that the worker gave the active session up with `failure`.
  /// The record is busy: the session's work was interrupted, and its
  /// revival resumes it from Storage.
  ///
  /// # Errors
  ///
  /// Returns an error when the record cannot be serialized or appended.
  pub fn record_failure(
    &mut self,
    active_session_id: &str,
    session_id: &str,
    session_file: Option<&str>,
    failure: WorkerFailure,
  ) -> Result<()> {
    self.land(WorkerRecoveryRecord {
      active_session_id: active_session_id.to_string(),
      session_id: session_id.to_string(),
      session_file: session_file.map(str::to_string),
      busy: true,
      operation: "failed".to_string(),
      recorded_at: crate::util::now_iso(),
      failure: Some(failure),
    })
  }

  /// Record every busy session's latest record again with a new
  /// `recorded_at`, so the revival age of its busy evidence counts from
  /// now. A busy worker calls this every
  /// [`crate::timeouts::BUSY_REFRESH_MS`]. The file stays bounded: the
  /// next all-idle record compacts it.
  ///
  /// # Errors
  ///
  /// Returns an error when a record cannot be serialized or appended.
  pub fn refresh_busy(&mut self) -> Result<()> {
    for previous in self.busy_records() {
      let record = WorkerRecoveryRecord {
        recorded_at: crate::util::now_iso(),
        ..previous
      };
      append_record(&self.path, &serde_json::to_value(&record)?)?;
      self.latest.insert(record.active_session_id.clone(), record);
    }
    Ok(())
  }

  /// The busy refresh tick of a session with work: every busy record
  /// again with a new `recorded_at` ([`Self::refresh_busy`]), and, when
  /// this session's latest record is idle or missing (work after a run's
  /// end record: an auto-compaction, a queued input, a background job), a
  /// new busy record, so the work is revived after a crash.
  ///
  /// # Errors
  ///
  /// Returns an error when a record cannot be serialized or appended.
  pub fn refresh_session_busy(
    &mut self,
    active_session_id: &str,
    session_id: &str,
    session_file: Option<&str>,
  ) -> Result<()> {
    self.refresh_busy()?;
    if self
      .latest
      .get(active_session_id)
      .is_some_and(|record| record.busy)
    {
      return Ok(());
    }
    self.record(
      active_session_id,
      session_id,
      session_file,
      /*busy*/ true,
      "refresh",
    )
  }

  /// The worker failure a session's latest record carries, if any: why
  /// the worker that wrote the journal last gave its session up.
  #[must_use]
  pub fn read_failure(path: &Path) -> Option<WorkerFailure> {
    parse_worker_records(path)
      .into_values()
      .find_map(|record| record.failure)
  }

  fn land(&mut self, record: WorkerRecoveryRecord) -> Result<()> {
    if let Some(previous) = self.latest.get(&record.active_session_id) {
      if previous.busy == record.busy
        && previous.operation == record.operation
        && previous.session_file == record.session_file
        && previous.failure == record.failure
      {
        return Ok(());
      }
    }
    append_record(&self.path, &serde_json::to_value(&record)?)?;
    self.latest.insert(record.active_session_id.clone(), record);
    if self.latest.values().all(|entry| !entry.busy) {
      self.compact()?;
    }
    Ok(())
  }

  #[must_use]
  pub fn get_latest(&self) -> Vec<WorkerRecoveryRecord> {
    self.latest.values().cloned().collect()
  }

  fn compact(&self) -> Result<()> {
    let records: Vec<Value> = self
      .latest
      .values()
      .map(serde_json::to_value)
      .collect::<std::result::Result<_, _>>()?;
    rewrite_records(&self.path, &records, Finalize::Bare)
  }
}

#[cfg(test)]
#[path = "journal_tests.rs"]
mod tests;
