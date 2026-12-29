use super::*;

fn record(path: &str, tag: &str, runs: Vec<(u32, u32)>) -> SeenRecord {
  SeenRecord {
    path: PathBuf::from(path),
    tag: tag.to_owned(),
    digest: "0123456789abcdef".to_owned(),
    runs,
  }
}

/// The records come back in order; a torn line, and the append that
/// landed after it, are skipped, and the later records still load.
#[test]
fn records_round_trip_and_a_torn_line_loses_only_itself() {
  let dir = tempfile::tempdir().expect("dir");
  let log = SeenLog::in_storage(dir.path());
  assert_eq!(log.load(), Vec::new());
  let first = record("/w/a.rs", "AB12", vec![(1, 3), (7, 7)]);
  log.append(&first);
  std::fs::OpenOptions::new()
    .append(true)
    .open(dir.path().join(SEEN_LOG_FILE))
    .expect("open")
    .write_all(b"{\"path\":\"/w/b")
    .expect("torn");
  log.append(&record("/w/b.rs", "CD34", vec![(2, 2)]));
  let last = record("/w/c.rs", "EF56", vec![(4, 9)]);
  log.append(&last);
  assert_eq!(log.load(), vec![first, last]);
}
