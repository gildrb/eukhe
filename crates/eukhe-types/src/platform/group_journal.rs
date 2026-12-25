use std::collections::HashMap;
use std::fs::{File, OpenOptions};
use std::io::Write as _;
use std::os::unix::fs::OpenOptionsExt as _;
use std::path::Path;
use std::sync::{Mutex, OnceLock, PoisonError};

use serde::{Deserialize, Serialize};

use super::process::process_start_id;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
  tag = "state",
  rename_all = "snake_case",
  rename_all_fields = "camelCase"
)]
enum Record {
  /// The group is running; `start_id` is its leader's recorded identity.
  Running {
    /// The group id: the pid of its leader, the spawned command.
    pgid: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    start_id: Option<String>,
  },
  /// The group has ended.
  Stopped {
    /// The group id: the pid of its leader, the spawned command.
    pgid: u32,
  },
}

impl Record {
  fn pgid(&self) -> u32 {
    match self {
      Record::Running { pgid, .. } | Record::Stopped { pgid } => *pgid,
    }
  }
}

struct Journal {
  file: File,
  running: usize,
}

static JOURNAL: OnceLock<Mutex<Journal>> = OnceLock::new();

/// # Errors
pub fn open(path: &Path) -> std::io::Result<()> {
  let file = OpenOptions::new()
    .create(true)
    .append(true)
    .mode(0o600)
    .open(path)?;
  JOURNAL
    .set(Mutex::new(Journal { file, running: 0 }))
    .map_err(|_| std::io::Error::other("the process group journal is already open"))
}

fn append(file: &mut File, record: &Record) {
  let mut line = serde_json::to_vec(record).expect("a journal record serializes");
  line.push(b'\n');
  if let Err(error) = file.write_all(&line) {
    tracing::warn!(%error, pgid = record.pgid(), "the process group journal write failed");
  }
}

#[must_use = "the group is recorded only while the guard lives"]
pub struct RunningGroup(Option<u32>);

impl RunningGroup {
  pub fn record(pgid: u32) -> Self {
    let Some(journal) = JOURNAL.get() else {
      return Self(None);
    };
    // The identity read may spawn `ps` (macOS): outside the lock.
    let record = Record::Running {
      pgid,
      start_id: process_start_id(pgid),
    };
    let mut journal = journal.lock().unwrap_or_else(PoisonError::into_inner);
    journal.running += 1;
    append(&mut journal.file, &record);
    Self(Some(pgid))
  }
}

impl Drop for RunningGroup {
  fn drop(&mut self) {
    let (Some(pgid), Some(journal)) = (self.0, JOURNAL.get()) else {
      return;
    };
    let mut journal = journal.lock().unwrap_or_else(PoisonError::into_inner);
    journal.running = journal.running.saturating_sub(1);
    if journal.running > 0 {
      append(&mut journal.file, &Record::Stopped { pgid });
    } else if let Err(error) = journal.file.set_len(0) {
      tracing::warn!(%error, "the process group journal did not empty");
    }
  }
}

/// # Errors
pub fn reap(path: &Path) -> std::io::Result<Vec<u32>> {
  let contents = match std::fs::read_to_string(path) {
    Ok(contents) => contents,
    Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
    Err(error) => return Err(error),
  };
  let mut latest: HashMap<u32, Record> = HashMap::new();
  for record in contents
    .lines()
    .filter_map(|line| serde_json::from_str::<Record>(line).ok())
  {
    latest.insert(record.pgid(), record);
  }
  let mut signaled: Vec<u32> = latest
    .into_values()
    .filter_map(|record| match record {
      Record::Running { pgid, start_id } => {
        if start_id
          .as_ref()
          .is_some_and(|recorded| process_start_id(pgid).as_ref() != Some(recorded))
        {
          return None;
        }
        // Group 0 is the caller's own and 1 is init's: never a command's.
        let group = i32::try_from(pgid).ok().filter(|group| *group > 1)?;
        nix::sys::signal::killpg(
          nix::unistd::Pid::from_raw(group),
          nix::sys::signal::Signal::SIGKILL,
        )
        .ok()
        .map(|()| pgid)
      }
      Record::Stopped { .. } => None,
    })
    .collect();
  signaled.sort_unstable();
  std::fs::remove_file(path).or_else(|error| {
    if error.kind() == std::io::ErrorKind::NotFound {
      Ok(())
    } else {
      Err(error)
    }
  })?;
  Ok(signaled)
}

#[cfg(test)]
#[path = "group_journal_tests.rs"]
mod tests;
