use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};

pub(crate) const RECOVERY_JOURNAL_SUFFIX: &str = ".recovery.jsonl";

const GROUP_JOURNAL_SUFFIX: &str = ".groups.jsonl";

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

#[derive(Debug, Clone, Copy)]
pub(crate) enum Finalize {
  Synced,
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
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub failure: Option<WorkerFailure>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, thiserror::Error)]
#[serde(
  tag = "kind",
  rename_all = "camelCase",
  rename_all_fields = "camelCase"
)]
pub enum WorkerFailure {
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

pub struct WorkerRecoveryJournal {
  path: std::path::PathBuf,
  latest: HashMap<String, WorkerRecoveryRecord>,
}

impl WorkerRecoveryJournal {
  /// # Errors
  pub fn open(path: &Path) -> Result<Self> {
    if let Some(parent) = path.parent() {
      fs::create_dir_all(parent)?;
    }
    Ok(WorkerRecoveryJournal {
      path: path.to_path_buf(),
      latest: parse_worker_records(path),
    })
  }

  /// # Errors
  pub fn read_latest(path: &Path) -> Result<Vec<WorkerRecoveryRecord>> {
    Ok(parse_worker_records(path).into_values().collect())
  }

  #[must_use]
  pub fn read_interrupted(path: &Path) -> bool {
    parse_worker_records(path)
      .values()
      .any(|record| record.busy)
  }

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

  /// # Errors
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

  /// # Errors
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

  /// # Errors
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

  /// # Errors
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

  /// # Errors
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
