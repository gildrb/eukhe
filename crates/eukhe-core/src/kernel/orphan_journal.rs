use std::collections::HashMap;
use std::path::Path;

pub const ORPHAN_PROCESS_JOURNAL_ENV: &str = "EUKHE_INTERNAL_ORPHAN_PROCESS_JOURNAL";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActiveOrphanProcess {
  pub pid: i32,
  pub kernel_pid: Option<i32>,
  pub process_start_id: Option<String>,
}

#[must_use]
pub fn get_process_start_id(pid: i32) -> Option<String> {
  if pid <= 0 {
    return None;
  }
  eukhe_types::platform::process::process_start_id(pid as u32)
}

/// # Errors
/// # Panics
pub fn read_active_orphan_processes(path: &Path) -> anyhow::Result<Vec<ActiveOrphanProcess>> {
  let owner_pid = i64::from(std::process::id());
  let contents = match std::fs::read_to_string(path) {
    Ok(c) => c,
    Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
    Err(e) => return Err(e.into()),
  };
  let mut latest: HashMap<i64, serde_json::Value> = HashMap::new();
  for line in contents.split('\n') {
    if line.is_empty() {
      continue;
    }
    let Ok(record) = serde_json::from_str::<serde_json::Value>(line) else {
      continue;
    };
    let valid = record["version"] == 1
      && record["pid"].as_i64().is_some_and(|p| p > 0)
      && record["ownerPid"].as_i64() == Some(owner_pid)
      && record["active"].is_boolean()
      && record["recordedAt"].is_string();
    if valid {
      latest.insert(record["pid"].as_i64().unwrap(), record);
    }
  }
  let mut out: Vec<ActiveOrphanProcess> = latest
    .into_values()
    .filter(|record| record["active"].as_bool() == Some(true))
    .map(|record| ActiveOrphanProcess {
      pid: record["pid"].as_i64().unwrap() as i32,
      kernel_pid: record["kernelPid"].as_i64().map(|p| p as i32),
      process_start_id: record["processStartId"].as_str().map(str::to_string),
    })
    .collect();
  out.sort_by_key(|o| o.pid);
  Ok(out)
}

#[must_use]
pub fn is_orphan_process_identity_current(orphan: &ActiveOrphanProcess) -> bool {
  match &orphan.process_start_id {
    None => false,
    Some(recorded) => get_process_start_id(orphan.pid).as_deref() == Some(recorded.as_str()),
  }
}

fn should_reap(orphan: &ActiveOrphanProcess) -> bool {
  match orphan.process_start_id {
    None => true,
    Some(_) => is_orphan_process_identity_current(orphan),
  }
}

#[must_use]
pub fn kill_orphan_process(pid: i32) -> bool {
  crate::platform::process::kill_process_group_or_pid(pid)
}

/// # Errors
pub fn reap_kernel_orphan_processes(journal: &Path, kernel_pid: i32) -> anyhow::Result<()> {
  for orphan in read_active_orphan_processes(journal)? {
    if orphan.kernel_pid != Some(kernel_pid) || orphan.pid == kernel_pid {
      continue;
    }
    if !should_reap(&orphan) {
      continue;
    }
    let _ = kill_orphan_process(orphan.pid);
  }
  if let Err(error) = std::fs::remove_file(journal) {
    if error.kind() != std::io::ErrorKind::NotFound {
      return Err(error.into());
    }
  }
  Ok(())
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn process_start_id_reads_the_platform_ladder() {
    let id = get_process_start_id(std::process::id() as i32);
    let id = id.expect("own pid must be readable");
    assert!(id.starts_with("proc:") || id.starts_with("ps:"));
  }
}
