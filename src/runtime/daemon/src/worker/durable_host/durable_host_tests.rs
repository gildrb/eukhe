use super::*;

#[test]
fn a_session_path_names_its_storage_dir() {
  let dir = Path::new("/s/0192a000-0000-7000-8000-0000000000f1");
  assert_eq!(
    storage_for_path(dir),
    (
      "0192a000-0000-7000-8000-0000000000f1".to_owned(),
      dir.to_path_buf()
    )
  );
  // A legacy JSONL file maps to the sibling directory it imports into.
  assert_eq!(
    storage_for_path(Path::new("/s/abc.jsonl")),
    ("abc".to_owned(), PathBuf::from("/s/abc"))
  );
}

#[test]
fn a_session_exists_as_a_commit_log_or_a_legacy_file() -> std::io::Result<()> {
  let root = tempfile::tempdir().expect("tempdir");
  let legacy = root.path().join("abc.jsonl");
  assert!(!session_exists(&legacy)?);
  std::fs::write(&legacy, "").expect("legacy file");
  assert!(session_exists(&legacy)?);
  assert!(session_exists(&root.path().join("abc"))?);
  let stored = root.path().join("def");
  assert!(!session_exists(&stored)?);
  std::fs::create_dir(&stored).expect("storage dir");
  assert!(!session_exists(&stored)?);
  assert!(!session_exists(&root.path().join("def.jsonl"))?);
  std::fs::write(stored.join("main.jsonl"), "{}\n").expect("log marker");
  assert!(session_exists(&stored)?);
  assert!(session_exists(&root.path().join("def.jsonl"))?);
  Ok(())
}
