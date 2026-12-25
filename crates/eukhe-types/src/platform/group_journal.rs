use std::collections::HashMap;
use std::fs::{File, OpenOptions};
use std::io::Write as _;
use std::os::unix::fs::OpenOptionsExt as _;
use std::path::Path;
use std::sync::{Mutex, OnceLock, PoisonError};

use serde::{Deserialize, Serialize};

use super::process::process_start_id;

/// One journal line.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Record {
  /// The group id: the pid of its leader, the spawned command.
  pgid: u32,
  /// The leader's start identity when the group was recorded running.
  #[serde(default, skip_serializing_if = "Option::is_none")]
  start_id: Option<String>,
  running: bool,
}

/// This process's open journal and the count of groups it records running.
struct Journal {
  file: File,
  running: usize,
}

static JOURNAL: OnceLock<Mutex<Journal>> = OnceLock::new();

/// Open `path` as this process's group journal (a session worker, once at
/// startup). Until it is open, [`RunningGroup::record`] records nothing.
///
/// # Errors
///
/// The file does not open, or this process already opened its journal.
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

/// Append `record`; a failed write loses only this group's protection.
fn append(file: &mut File, record: &Record) {
  let mut line = serde_json::to_vec(record).expect("a journal record serializes");
  line.push(b'\n');
  if let Err(error) = file.write_all(&line) {
    tracing::warn!(%error, pgid = record.pgid, "the process group journal write failed");
  }
}

/// A process group recorded running in the journal until the guard drops.
#[must_use = "the group is recorded only while the guard lives"]
pub struct RunningGroup(Option<u32>);

impl RunningGroup {
  /// Record the group `pgid` leads (a child spawned into a group of its
  /// own: its pid) running. A process with no open journal records
  /// nothing.
  pub fn record(pgid: u32) -> Self {
    let Some(journal) = JOURNAL.get() else {
      return Self(None);
    };
    // The identity read may spawn `ps` (macOS): outside the lock.
    let record = Record {
      pgid,
      start_id: process_start_id(pgid),
      running: true,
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
      append(
        &mut journal.file,
        &Record {
          pgid,
          start_id: None,
          running: false,
        },
      );
    } else if let Err(error) = journal.file.set_len(0) {
      // Nothing runs: the journal starts over (appends follow the
      // new end).
      tracing::warn!(%error, "the process group journal did not empty");
    }
  }
}

/// Kill the groups the journal at `path` records running (a dead worker's)
/// with SIGKILL, then delete it. A group whose leader no longer has its
/// recorded start identity is left alone. Answers the groups signaled, in
/// order. A missing journal records nothing.
///
/// # Errors
///
/// The journal exists but does not read or delete.
pub fn reap(path: &Path) -> std::io::Result<Vec<u32>> {
  let contents = match std::fs::read_to_string(path) {
    Ok(contents) => contents,
    Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
    Err(error) => return Err(error),
  };
  let mut latest: HashMap<u32, Record> = HashMap::new();
  // A kill can cut only the last line short: an unreadable line is skipped.
  for record in contents
    .lines()
    .filter_map(|line| serde_json::from_str::<Record>(line).ok())
  {
    latest.insert(record.pgid, record);
  }
  let mut signaled: Vec<u32> = latest
    .into_values()
    .filter(|record| record.running)
    .filter(|record| {
      if let Some(recorded) = &record.start_id {
        process_start_id(record.pgid).as_ref() == Some(recorded)
      } else {
        true
      }
    })
    .filter_map(|record| {
      // Group 0 is the caller's own and 1 is init's: never a command's.
      let group = i32::try_from(record.pgid).ok().filter(|group| *group > 1)?;
      nix::sys::signal::killpg(
        nix::unistd::Pid::from_raw(group),
        nix::sys::signal::Signal::SIGKILL,
      )
      .ok()
      .map(|()| record.pgid)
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
