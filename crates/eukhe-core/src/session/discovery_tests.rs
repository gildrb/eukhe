use super::*;
use eukhe_types::session::FileEntry;

fn write_session(dir: &Path, id: &str, cwd: &str) -> PathBuf {
  let path = dir.join(format!("{id}.jsonl"));
  let header = FileEntry::Header {
    header: eukhe_types::session::SessionHeader {
      id: id.into(),
      version: Some(3),
      timestamp: "2026-01-01T00:00:00.000Z".to_string(),
      cwd: cwd.to_string(),
      parent_session: None,
      rlm_depth: Some(0),
      git: None,
      rest: serde_json::Map::default(),
    },
  };
  std::fs::write(
    &path,
    format!("{}\n", serde_json::to_string(&header).unwrap()),
  )
  .unwrap();
  path
}

fn temp_dir() -> tempfile::TempDir {
  tempfile::tempdir().unwrap()
}

#[test]
fn path_like_selectors_pass_through() {
  assert!(looks_like_session_path("./a.jsonl"));
  assert!(looks_like_session_path("dir/session"));
  assert!(!looks_like_session_path("01a0ab79"));
  let resolved = resolve_session_path("some/file.jsonl", Path::new("/w"), Path::new("/s")).unwrap();
  assert_eq!(
    resolved,
    ResolvedSession::Path(PathBuf::from("some/file.jsonl"))
  );
}

#[test]
fn empty_cwd_headers_are_skipped() {
  let dir = temp_dir();
  let empty = write_session(dir.path(), "emptycwd", "");
  let valid = write_session(dir.path(), "validcwd", "/work");
  let headers = scan_session_headers(dir.path());
  assert_eq!(headers.len(), 1);
  assert_eq!(headers[0].path, valid);
  assert_ne!(headers[0].path, empty);
}

#[test]
fn exact_local_match_resolves_by_normalized_id() {
  let dir = temp_dir();
  let path = write_session(dir.path(), "01a0ab79-503d-768f-bfe5-19a937ded438", "/work");
  let resolved = resolve_session_path("01A0AB79-503D", Path::new("/work"), dir.path()).unwrap();
  assert_eq!(resolved, ResolvedSession::Local(path));
}

#[test]
fn global_match_reports_the_session_cwd() {
  let dir = temp_dir();
  let path = write_session(dir.path(), "abcdef12", "/other/project");
  let resolved = resolve_session_path("abcdef12", Path::new("/work"), dir.path()).unwrap();
  assert_eq!(
    resolved,
    ResolvedSession::Global {
      path,
      cwd: PathBuf::from("/other/project")
    }
  );
}

#[test]
fn ambiguous_matches_error_with_ids() {
  let dir = temp_dir();
  write_session(dir.path(), "aaaa0001", "/work");
  write_session(dir.path(), "aaaa0002", "/work");
  let error = resolve_session_path("aaaa", Path::new("/work"), dir.path()).unwrap_err();
  // Directory scan order is filesystem-dependent (TS readdir is too):
  // compare the match set, not its order.
  match &error {
    SessionSelectorError::Ambiguous { selector, matches } => {
      assert_eq!(selector, "aaaa");
      let mut sorted = matches.clone();
      sorted.sort();
      assert_eq!(sorted, vec!["aaaa0001".to_string(), "aaaa0002".to_string()]);
    }
    other @ SessionSelectorError::NotFound { .. } => {
      panic!("expected an ambiguous error, got {other:?}")
    }
  }
  // The rendered message lists matches in scan order; only the shape is
  // order-independent to assert here.
  let message = error.message();
  assert!(message.starts_with("Ambiguous saved session \"aaaa\": matches "));
  assert!(message.contains("aaaa0001"));
  assert!(message.contains("aaaa0002"));
}

#[test]
fn not_found_offers_a_close_suggestion() {
  let dir = temp_dir();
  write_session(dir.path(), "01a0ab79-503d-768f-bfe5-19a937ded438", "/work");
  let error = resolve_session_path(
    "01a0ab79-503d-768f-bfee5-19a937ded438",
    Path::new("/work"),
    dir.path(),
  )
  .unwrap_err();
  assert_eq!(
    error.suggestion().unwrap(),
    " Did you mean '01a0ab79-503d-768f-bfe5-19a937ded438'?"
  );
  match &error {
    SessionSelectorError::NotFound {
      suggestion: Some(suggestion),
      ..
    } => assert_eq!(suggestion, "01a0ab79-503d-768f-bfe5-19a937ded438"),
    other => panic!("expected a suggestion, got {other:?}"),
  }
}
