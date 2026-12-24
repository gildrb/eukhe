use std::fs;
use std::path::{Path, PathBuf};

use eukhe_jj as jj;

/// A plain directory `repo` under a temp root, with one tracked file, one
/// untracked non-ignored file and one ignored build output.
fn repo() -> (tempfile::TempDir, PathBuf) {
  let tmp = tempfile::tempdir().unwrap();
  let root = tmp.path().join("repo");
  fs::create_dir_all(&root).unwrap();
  write(&root, "a.txt", "base");
  write(&root, ".gitignore", "target/\n");
  write(&root, "target/out", "ignored");
  write(&root, "notes.txt", "untracked");
  (tmp, root)
}

fn write(root: &Path, path: &str, text: &str) {
  let path = root.join(path);
  fs::create_dir_all(path.parent().unwrap()).unwrap();
  fs::write(path, text).unwrap();
}

fn names(entries: &[jj::WorkspaceEntry]) -> Vec<&str> {
  entries.iter().map(|entry| entry.name.as_str()).collect()
}

#[tokio::test]
async fn add_creates_a_checkout_of_the_current_state() {
  let (tmp, root) = repo();
  let added = jj::add(&root, "agent", None).await.unwrap();
  assert_eq!(added.name, "agent");
  assert_eq!(added.path, tmp.path().join("repo-agent"));
  // The checkout carries the tracked and the untracked non-ignored files; the
  // ignored build output stays out.
  assert_eq!(
    fs::read_to_string(added.path.join("a.txt")).unwrap(),
    "base"
  );
  assert_eq!(
    fs::read_to_string(added.path.join("notes.txt")).unwrap(),
    "untracked"
  );
  assert!(!added.path.join("target/out").exists());
  assert!(added.path.join(".jj").is_dir());
  let listed = jj::list(&root).await.unwrap();
  assert_eq!(names(&listed), ["agent", "default"]);
  let agent = listed.iter().find(|e| e.name == "agent").unwrap();
  assert_eq!(agent.path.as_deref(), Some(added.path.as_path()));
  assert!(!agent.current);
  assert!(listed.iter().any(|e| e.name == "default" && e.current));
  // A taken name and a non-empty destination are refused.
  assert!(jj::add(&root, "agent", None).await.is_err());
  let occupied = tmp.path().join("occupied");
  write(&occupied, "x.txt", "x");
  assert!(jj::add(&root, "other", Some(&occupied)).await.is_err());
}

#[tokio::test]
async fn add_colocates_with_an_existing_git_worktree() {
  let (_tmp, root) = repo();
  let init = std::process::Command::new("git")
    .args(["init", "-q"])
    .current_dir(&root)
    .status()
    .unwrap();
  assert!(init.success());
  let added = jj::add(&root, "agent", None).await.unwrap();
  assert!(root.join(".jj").is_dir());
  let exclude = fs::read_to_string(root.join(".git/info/exclude")).unwrap();
  assert!(exclude.lines().any(|line| line.trim() == ".jj/"));
  assert_eq!(
    fs::read_to_string(added.path.join("a.txt")).unwrap(),
    "base"
  );
}

#[tokio::test]
async fn status_snapshots_and_merge_keeps_conflicts_non_blocking() {
  let (_tmp, root) = repo();
  let added = jj::add(&root, "agent", None).await.unwrap();
  assert_eq!(
    jj::status(&added.path).await.unwrap().changes,
    Vec::<PathBuf>::new()
  );
  write(&root, "a.txt", "ours");
  write(&root, "parent-only.txt", "p");
  assert_eq!(
    jj::status(&root).await.unwrap().changes,
    vec![PathBuf::from("a.txt"), PathBuf::from("parent-only.txt")]
  );
  write(&added.path, "a.txt", "theirs");
  write(&added.path, "b.txt", "theirs-new");
  assert_eq!(
    jj::status(&added.path).await.unwrap().changes,
    vec![PathBuf::from("a.txt"), PathBuf::from("b.txt")]
  );
  let merged = jj::merge(&root, "agent").await.unwrap();
  assert_eq!(merged.target, "default");
  assert_eq!(merged.source, "agent");
  assert_eq!(merged.conflicts, vec![PathBuf::from("a.txt")]);
  assert!(merged.changes.contains(&PathBuf::from("b.txt")));
  // The conflict did not block: the file carries both sides.
  let text = fs::read_to_string(root.join("a.txt")).unwrap();
  assert!(text.contains("ours") && text.contains("theirs"), "{text}");
  assert_eq!(
    fs::read_to_string(root.join("b.txt")).unwrap(),
    "theirs-new"
  );
  assert_eq!(
    fs::read_to_string(root.join("parent-only.txt")).unwrap(),
    "p"
  );
  // The snapshot keeps the conflict and reports it.
  assert_eq!(
    jj::status(&root).await.unwrap().conflicts,
    vec![PathBuf::from("a.txt")]
  );
}

#[tokio::test]
async fn undo_restores_the_previous_operation_and_working_copies() {
  let (_tmp, root) = repo();
  let added = jj::add(&root, "agent", None).await.unwrap();
  write(&root, "a.txt", "changed");
  assert_eq!(
    jj::status(&root).await.unwrap().changes,
    vec![PathBuf::from("a.txt")]
  );
  let undone = jj::undo(&root).await.unwrap();
  assert_eq!(
    undone.workspaces,
    vec!["agent".to_owned(), "default".to_owned()]
  );
  assert_eq!(fs::read_to_string(root.join("a.txt")).unwrap(), "base");
  assert_eq!(
    fs::read_to_string(added.path.join("a.txt")).unwrap(),
    "base"
  );
  assert_eq!(
    jj::status(&root).await.unwrap().changes,
    Vec::<PathBuf>::new()
  );
}

#[tokio::test]
async fn add_refuses_a_destination_inside_a_recorded_workspace() {
  let (tmp, root) = repo();
  let added = jj::add(&root, "agent", None).await.unwrap();
  // A checkout inside another workspace would be tracked by that workspace.
  let nested = added.path.join("nested");
  assert!(jj::add(&root, "other", Some(&nested)).await.is_err());
  // Even after its directory disappears, the recorded root still holds the
  // name: reusing it would let two workspaces map to one path.
  fs::remove_dir_all(&added.path).unwrap();
  assert!(jj::add(&root, "other", Some(&added.path)).await.is_err());
  assert!(jj::remove(&root, "agent").await.is_ok());
  assert!(jj::add(&root, "other", Some(&added.path)).await.is_ok());
  let _ = tmp;
}

#[tokio::test]
async fn init_and_track_all_import_ignored_files_and_add_a_child_workspace() {
  let tmp = tempfile::tempdir().unwrap();
  let seed = tmp.path().join("seed");
  fs::create_dir_all(&seed).unwrap();
  write(&seed, "a.txt", "a0");
  write(&seed, ".gitignore", "target/\nsecret.txt\n");
  write(&seed, "secret.txt", "kept");
  write(&seed, "target/out", "built");
  jj::init(&seed).await.unwrap();
  // A second init of the same root is refused.
  assert!(jj::init(&seed).await.is_err());
  jj::track_all(&seed).await.unwrap();
  let child = tmp.path().join("child");
  let added = jj::add(&seed, "child", Some(&child)).await.unwrap();
  assert_eq!(added.path, child);
  // The checkout holds every seeded file, the ignored ones included.
  assert_eq!(
    fs::read_to_string(child.join("secret.txt")).unwrap(),
    "kept"
  );
  assert_eq!(fs::read_to_string(child.join("a.txt")).unwrap(), "a0");
  assert!(child.join(".jj").is_dir());
  assert_eq!(
    jj::status(&child).await.unwrap().changes,
    Vec::<PathBuf>::new()
  );
  // An edit to a tracked-when-ignored file is a change; a new ignored file
  // stays untracked and out of the changes.
  write(&child, "secret.txt", "changed");
  write(&child, "target/new", "output");
  write(&child, "b.txt", "new");
  assert_eq!(
    jj::status(&child).await.unwrap().changes,
    vec![PathBuf::from("b.txt"), PathBuf::from("secret.txt")]
  );
  // The seed workspace keeps its files: the checkout is a copy.
  assert_eq!(fs::read_to_string(seed.join("a.txt")).unwrap(), "a0");
  assert_eq!(fs::read_to_string(seed.join("secret.txt")).unwrap(), "kept");
}

#[tokio::test]
async fn remove_forgets_and_deletes_the_workspace() {
  let (_tmp, root) = repo();
  let added = jj::add(&root, "agent", None).await.unwrap();
  assert!(jj::remove(&root, "default").await.is_err());
  assert!(jj::remove(&root, "missing").await.is_err());
  assert!(jj::remove(&added.path, "agent").await.is_err());
  let removed = jj::remove(&root, "agent").await.unwrap();
  assert_eq!(removed.name, "agent");
  assert_eq!(removed.path.as_deref(), Some(added.path.as_path()));
  assert!(!added.path.exists());
  assert_eq!(names(&jj::list(&root).await.unwrap()), ["default"]);
}
