use std::collections::HashMap;
use std::path::{Path, PathBuf};

use eukhe_bend::rules::config;
use serde::{Deserialize, Serialize};

use crate::resources::settings::storage::{atomic_write_with, AtomicWriteOptions};

const FILE_VERSION: u8 = 1;
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpConnectionRecord {
  pub connection_id: String,
  pub service_id: String,
  pub endpoint: String,
  pub label: String,
  pub status: McpConnectionStatus,
  pub created_at: u64,
  pub updated_at: u64,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub verified_at: Option<u64>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub tool_count: Option<usize>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub last_error: Option<String>,
  #[serde(rename = "attemptId", default, skip_serializing_if = "Option::is_none")]
  pub attempt_id: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum McpConnectionStatus {
  Connected,
  Pending,
  Error,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ConnectionsFile {
  version: u8,
  #[serde(default)]
  connections: HashMap<String, McpConnectionRecord>,
}

#[derive(Debug)]
pub struct McpConnectionStore {
  path: PathBuf,
  records: HashMap<String, McpConnectionRecord>,
  load_error: Option<String>,
}

enum DiskRead {
  Missing,
  Parsed(HashMap<String, McpConnectionRecord>),
  Broken(String),
}

fn record_valid(record: &McpConnectionRecord) -> bool {
  !record.connection_id.is_empty()
    && !record.service_id.is_empty()
    && !record.endpoint.is_empty()
    && !record.label.is_empty()
    && record.created_at > 0
    && record.updated_at > 0
}

impl McpConnectionStore {
  pub fn open(path: impl Into<PathBuf>) -> Self {
    let mut store = Self {
      path: path.into(),
      records: HashMap::new(),
      load_error: None,
    };
    store.load();
    store
  }

  pub fn in_memory() -> Self {
    Self {
      path: PathBuf::new(),
      records: HashMap::new(),
      load_error: None,
    }
  }

  pub fn load(&mut self) {
    if self.path.as_os_str().is_empty() {
      return;
    }
    match read_records(&self.path) {
      DiskRead::Missing => {
        self.records = HashMap::new();
        self.load_error = None;
      }
      DiskRead::Parsed(records) => {
        self.records = records;
        self.load_error = None;
      }
      DiskRead::Broken(reason) => {
        self.records = HashMap::new();
        self.load_error = Some(reason);
      }
    }
  }

  pub fn load_error(&self) -> Option<&str> {
    self.load_error.as_deref()
  }

  pub fn records(&self) -> Vec<McpConnectionRecord> {
    let mut records: Vec<McpConnectionRecord> = self.records.values().cloned().collect();
    records.sort_by(|a, b| a.connection_id.cmp(&b.connection_id));
    records
  }

  pub(crate) fn by_id(&self) -> &HashMap<String, McpConnectionRecord> {
    &self.records
  }

  pub fn get(&self, connection_id: &str) -> Option<&McpConnectionRecord> {
    self.records.get(connection_id)
  }

  #[cfg(test)]
  pub fn upsert(&mut self, record: &McpConnectionRecord) -> Result<(), anyhow::Error> {
    self.with_disk_state(|_| {
      Some(config::Edit::Set(
        record.connection_id.clone(),
        record.clone(),
      ))
    })
  }

  pub fn remove(&mut self, connection_id: &str) -> Result<(), anyhow::Error> {
    self.with_disk_state(|_| Some(config::Edit::Delete(connection_id.to_string())))
  }

  pub fn apply_verify_result(
    &mut self,
    record: &McpConnectionRecord,
    still_current: bool,
  ) -> Result<bool, anyhow::Error> {
    let connection_id = record.connection_id.clone();
    let mut committed = false;
    self.with_disk_state(|records| {
      let commit = still_current
        && records
          .get(&connection_id)
          .is_none_or(|existing| existing.attempt_id.is_none());
      committed = commit;
      commit.then(|| config::Edit::Set(connection_id, record.clone()))
    })?;
    Ok(committed)
  }

  fn with_disk_state(
    &mut self,
    change: impl FnOnce(
      &HashMap<String, McpConnectionRecord>,
    ) -> Option<config::Edit<String, McpConnectionRecord>>,
  ) -> Result<(), anyhow::Error> {
    if self.path.as_os_str().is_empty() {
      if let Some(edit) = change(&self.records) {
        let read = config::Read::Parsed(std::mem::take(&mut self.records).into_iter().collect());
        let Some(records) = config::rmw(read, edit) else {
          anyhow::bail!("the compiled core refused the in-memory connections");
        };
        self.records = records.into_iter().collect();
      }
      return Ok(());
    }
    let lock =
      eukhe_platform::lock_dir::LockDir::acquire(&self.path, std::time::Duration::from_secs(10))
        .map_err(|error| anyhow::anyhow!("connection store lock: {error}"))?;
    let (records, broken) = match read_records(&self.path) {
      DiskRead::Missing => (None, None),
      DiskRead::Parsed(records) => (Some(records), None),
      DiskRead::Broken(reason) => (None, Some(reason)),
    };
    let none = HashMap::new();
    let edit = change(records.as_ref().unwrap_or(&none));
    let written = edit.map(|edit| {
      let read = match (records, &broken) {
        (_, Some(_)) => config::Read::Broken,
        (Some(records), None) => config::Read::Parsed(records.into_iter().collect()),
        (None, None) => config::Read::Missing,
      };
      config::rmw(read, edit)
    });
    match (written, broken) {
      (Some(Some(records)), _) => {
        let records: HashMap<String, McpConnectionRecord> = records.into_iter().collect();
        write_records(&self.path, &records)?;
        drop(lock);
        self.records = records;
        self.load_error = None;
        Ok(())
      }
      (Some(None) | None, Some(reason)) => {
        drop(lock);
        self.records = HashMap::new();
        self.load_error = Some(reason.clone());
        anyhow::bail!("{reason}");
      }
      (None, None) => Ok(()),
      (Some(None), None) => {
        anyhow::bail!("the compiled core refused a readable connections file")
      }
    }
  }
}

fn read_records(path: &Path) -> DiskRead {
  let content = match eukhe_platform::fs::missing(std::fs::read_to_string(path)) {
    Ok(Some(content)) => content,
    Ok(None) => return DiskRead::Missing,
    Err(error) => return DiskRead::Broken(format!("cannot read {}: {error}", path.display())),
  };
  let file = match serde_json::from_str::<ConnectionsFile>(&content) {
    Ok(file) => file,
    Err(error) => {
      return DiskRead::Broken(format!("cannot parse {}: {error}", path.display()));
    }
  };
  if file.version != FILE_VERSION {
    return DiskRead::Broken(format!(
      "{} has version {}; this build reads only version {FILE_VERSION}",
      path.display(),
      file.version
    ));
  }
  for (id, record) in &file.connections {
    if *id != record.connection_id || !record_valid(record) {
      return DiskRead::Broken(format!(
        "{} holds a connection record that is not valid: {id}",
        path.display()
      ));
    }
  }
  DiskRead::Parsed(file.connections)
}

fn write_records(
  path: &Path,
  records: &HashMap<String, McpConnectionRecord>,
) -> Result<(), anyhow::Error> {
  let ordered: std::collections::BTreeMap<&String, &McpConnectionRecord> = records.iter().collect();
  let doc = serde_json::json!({
      "version": FILE_VERSION,
      "connections": ordered,
  });
  atomic_write_with(
    path,
    &serde_json::to_string_pretty(&doc)?,
    AtomicWriteOptions { fsync: true },
  )?;
  Ok(())
}

pub fn new_pending_record(
  connection_id: &str,
  service_id: &str,
  label: &str,
  endpoint: &str,
) -> McpConnectionRecord {
  let now = super::now_ms();
  McpConnectionRecord {
    connection_id: connection_id.to_string(),
    service_id: service_id.to_string(),
    endpoint: endpoint.to_string(),
    label: label.to_string(),
    status: McpConnectionStatus::Pending,
    created_at: now,
    updated_at: now,
    verified_at: None,
    tool_count: None,
    last_error: None,
    attempt_id: None,
  }
}

#[cfg(test)]
#[path = "connection_store_tests.rs"]
mod tests;
