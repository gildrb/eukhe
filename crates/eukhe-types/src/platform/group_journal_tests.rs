use super::*;
use std::os::unix::process::ExitStatusExt as _;

/// A child in a group of its own that runs until killed.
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

/// The reap kills the groups whose latest line is running with the
/// leader's identity, and only those, then deletes the journal.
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
  // The torn last line of a killed writer.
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
