use super::*;

#[test]
fn session_snapshots_lie_in_the_work_root() {
  assert_eq!(
    session_snapshots_dir(
      Path::new("/home/u/.eukhe"),
      Path::new("/home/u/.eukhe/sessions/019a")
    ),
    Some(PathBuf::from("/home/u/.eukhe-work/kernels/019a"))
  );
}

/// Migration: an install upgraded with snapshots in the storage
/// (`<storage>/kernels/<conversation>`) finds them in the work root,
/// byte for byte, the storage keeping its other files; a second call
/// moves nothing.
#[test]
fn storage_snapshots_move_to_the_work_root() {
  let dir = tempfile::tempdir().unwrap();
  let agent_dir = dir.path().join("agent");
  let storage = agent_dir.join("sessions/019a");
  let old = storage.join("kernels/conv-1");
  std::fs::create_dir_all(&old).unwrap();
  std::fs::write(snapshot_path_in(&old), "dill").unwrap();
  std::fs::write(manifest_path_in(&old), "{}").unwrap();
  std::fs::write(storage.join("main.jsonl"), "{}\n").unwrap();
  move_storage_snapshots(&agent_dir, &storage).unwrap();
  move_storage_snapshots(&agent_dir, &storage).unwrap();
  let new = session_snapshots_dir(&agent_dir, &storage)
    .unwrap()
    .join("conv-1");
  let read = |path: PathBuf| std::fs::read_to_string(path).ok();
  assert_eq!(
    (
      read(snapshot_path_in(&new)),
      read(manifest_path_in(&new)),
      storage.join("kernels").exists(),
      read(storage.join("main.jsonl")),
      new.starts_with(dir.path().join("agent-work")),
    ),
    (
      Some("dill".to_owned()),
      Some("{}".to_owned()),
      false,
      Some("{}\n".to_owned()),
      true,
    )
  );
}

#[test]
fn paths_match_ts_layout() {
  assert_eq!(
    snapshot_path_in("/tmp/art"),
    PathBuf::from("/tmp/art/kernel-state.dill")
  );
  assert_eq!(
    manifest_path_in("/tmp/art"),
    PathBuf::from("/tmp/art/kernel-state.json")
  );
}
