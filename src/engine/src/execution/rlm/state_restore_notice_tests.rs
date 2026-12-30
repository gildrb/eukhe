use super::*;
use crate::execution::kernel::state_snapshot::SnapshotSkip;

fn restore(restored: Vec<&str>, failed: Vec<&str>) -> RestoreResult {
  RestoreResult {
    restored: restored.into_iter().map(str::to_owned).collect(),
    failed: failed
      .into_iter()
      .map(|name| SnapshotSkip {
        name: name.to_string(),
        reason: "cannot pickle".to_string(),
      })
      .collect(),
    path: std::path::PathBuf::from("/tmp/art/kernel-state.dill"),
  }
}

#[test]
fn full_revival_owes_no_notice() {
  assert_eq!(
    notice_content(&restore(vec!["data", "helper"], vec![])),
    None
  );
}

#[test]
fn fresh_kernel_owes_a_notice() {
  assert!(notice_content(&restore(vec![], vec![])).is_some());
}

#[test]
fn lost_names_are_named() {
  for result in [
    restore(vec!["data"], vec!["sock"]),
    restore(vec![], vec!["sock"]),
  ] {
    let content = notice_content(&result).expect("lost state owes a notice");
    assert!(content.contains("sock"));
    assert!(!content.contains("data"));
  }
}
