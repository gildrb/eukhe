use std::collections::HashMap;
use std::fs::{File, OpenOptions};
use std::io::Write as _;
use std::os::unix::fs::OpenOptionsExt as _;
use std::path::Path;
use std::sync::{Mutex, OnceLock, PoisonError};

use serde::{Deserialize, Serialize};

use super::process::process_start_id;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Record {
  pgid: u32,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  start_id: Option<String>,
  running: bool,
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
    tracing::warn!(%error, pgid = record.pgid, "the process group journal write failed");
  }
}

#[must_use = "the group is recorded only while the guard lives"]
pub struct RunningGroup(Option<u32>);

impl RunningGroup {
  pub fn record(pgid: u32) -> Self {
    let Some(journal) = JOURNAL.get() else {
      return Self(None);
    };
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
    latest.insert(record.pgid, record);
  }
  let mut signaled: Vec<u32> = latest
    .into_values()
    .filter(|record| record.running)
    .filter(|record| match &record.start_id {
      Some(recorded) => process_start_id(record.pgid).as_ref() == Some(recorded),
      None => true,
    })
    .filter_map(|record| {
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
  match std::fs::remove_file(path) {
    Ok(()) => Ok(signaled),
    Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(signaled),
    Err(error) => Err(error),
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use std::os::unix::process::ExitStatusExt as _;

  fn group_leader() -> std::process::Child {
    use std::os::unix::process::CommandExt as _;
    std::process::Command::new("sleep")
      .arg("600")
      .process_group(0)
      .spawn()
      .expect("spawn sleep")
  }

  fn line(record: &Record) -> String {
    format!("{}\n", serde_json::to_string(record).unwrap())
  }

  #[test]
  fn the_reap_kills_the_groups_recorded_running() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("w.groups.jsonl");
    let mut running = group_leader();
    let mut ended = group_leader();
    let mut recycled = group_leader();
    let running_pid = running.id();
    let ended_pid = ended.id();
    let recycled_pid = recycled.id();
    let journal = [
      Record {
        pgid: running_pid,
        start_id: process_start_id(running_pid),
        running: true,
      },
      Record {
        pgid: ended_pid,
        start_id: process_start_id(ended_pid),
        running: true,
      },
      Record {
        pgid: ended_pid,
        start_id: None,
        running: false,
      },
      Record {
        pgid: recycled_pid,
        start_id: Some("proc:another-process".to_string()),
        running: true,
      },
    ]
    .iter()
    .map(line)
    .collect::<String>();
    std::fs::write(&path, format!("{journal}{{\"pgid\":")).unwrap();

    assert_eq!(reap(&path).unwrap(), vec![running_pid]);

    assert_eq!(running.wait().unwrap().signal(), Some(9));
    assert!(!path.exists(), "the reaped journal is deleted");
    for leftover in [&mut ended, &mut recycled] {
      assert_eq!(leftover.try_wait().unwrap(), None, "left alone");
      leftover.kill().unwrap();
      leftover.wait().unwrap();
    }
  }

  #[test]
  fn a_missing_journal_records_nothing() {
    let dir = tempfile::tempdir().unwrap();
    assert_eq!(
      reap(&dir.path().join("none.jsonl")).unwrap(),
      Vec::<u32>::new()
    );
  }
}
