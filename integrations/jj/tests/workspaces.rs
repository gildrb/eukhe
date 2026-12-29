use std::fs;
use std::path::{Path, PathBuf};

use eukhe_jj as jj;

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
  let nested = added.path.join("nested");
  assert!(jj::add(&root, "other", Some(&nested)).await.is_err());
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
  assert!(jj::init(&seed).await.is_err());
  jj::track_all(&seed).await.unwrap();
  let child = tmp.path().join("child");
  let added = jj::add(&seed, "child", Some(&child)).await.unwrap();
  assert_eq!(added.path, child);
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
  write(&child, "secret.txt", "changed");
  write(&child, "target/new", "output");
  write(&child, "b.txt", "new");
  assert_eq!(
    jj::status(&child).await.unwrap().changes,
    vec![PathBuf::from("b.txt"), PathBuf::from("secret.txt")]
  );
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

#[tokio::test]
async fn undo_after_add_forgets_and_deletes_the_checkout() {
  let (_tmp, root) = repo();
  let added = jj::add(&root, "agent", None).await.unwrap();
  let undone = jj::undo(&root).await.unwrap();
  assert_eq!(undone.removed, ["agent"]);
  assert_eq!(names(&jj::list(&root).await.unwrap()), ["default"]);
  assert!(!added.path.exists());
  let again = jj::add(&root, "agent", None).await.unwrap();
  assert_eq!(again.path, added.path);
  assert_eq!(
    fs::read_to_string(again.path.join("a.txt")).unwrap(),
    "base"
  );
}

#[tokio::test]
async fn undo_keeps_unsnapshotted_edits_in_another_workspace() {
  let (_tmp, root) = repo();
  let added = jj::add(&root, "agent", None).await.unwrap();
  write(&root, "a.txt", "changed");
  assert_eq!(
    jj::status(&root).await.unwrap().changes,
    vec![PathBuf::from("a.txt")]
  );
  write(&added.path, "a.txt", "agent-unsaved");
  let undone = jj::undo(&root).await.unwrap();
  assert_eq!(undone.workspaces, ["default"]);
  assert_eq!(undone.kept, ["agent"]);
  assert_eq!(fs::read_to_string(root.join("a.txt")).unwrap(), "base");
  assert_eq!(
    fs::read_to_string(added.path.join("a.txt")).unwrap(),
    "agent-unsaved"
  );
  assert_eq!(
    jj::status(&added.path).await.unwrap().changes,
    vec![PathBuf::from("a.txt")]
  );
}

#[tokio::test]
async fn undo_after_remove_recreates_the_checkout() {
  let (_tmp, root) = repo();
  let added = jj::add(&root, "agent", None).await.unwrap();
  jj::remove(&root, "agent").await.unwrap();
  assert!(!added.path.exists());
  let undone = jj::undo(&root).await.unwrap();
  assert_eq!(undone.removed, Vec::<String>::new());
  assert_eq!(names(&jj::list(&root).await.unwrap()), ["agent", "default"]);
  assert!(added.path.join(".jj").is_dir());
  assert_eq!(
    fs::read_to_string(added.path.join("a.txt")).unwrap(),
    "base"
  );
  assert_eq!(
    jj::status(&added.path).await.unwrap().changes,
    Vec::<PathBuf>::new()
  );
}

#[tokio::test]
async fn undo_of_add_refuses_from_the_added_workspace_or_with_changes() {
  let (_tmp, root) = repo();
  let added = jj::add(&root, "agent", None).await.unwrap();
  let from_added = jj::undo(&added.path).await.unwrap_err();
  assert!(
    from_added
      .to_string()
      .contains("removes the current workspace"),
    "{from_added}"
  );
  write(&added.path, "a.txt", "unsaved");
  let with_changes = jj::undo(&root).await.unwrap_err();
  assert!(
    with_changes.to_string().contains("unsaved changes"),
    "{with_changes}"
  );
  assert_eq!(
    fs::read_to_string(added.path.join("a.txt")).unwrap(),
    "unsaved"
  );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn concurrent_first_adds_initialize_one_repository() {
  let tmp = tempfile::tempdir().unwrap();
  let root = tmp.path().join("repo");
  fs::create_dir_all(&root).unwrap();
  write(&root, "a.txt", "base");
  let mut threads = Vec::new();
  for worker in 0..6 {
    let root = root.clone();
    threads.push(std::thread::spawn(move || {
      let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
      runtime.block_on(jj::add(&root, &format!("w{worker}"), None))
    }));
  }
  for (worker, thread) in threads.into_iter().enumerate() {
    let added = thread
      .join()
      .unwrap()
      .unwrap_or_else(|error| panic!("worker {worker}: {error}"));
    assert_eq!(
      fs::read_to_string(added.path.join("a.txt")).unwrap(),
      "base"
    );
  }
  let listed = jj::list(&root).await.unwrap();
  let mut got: Vec<&str> = names(&listed);
  got.sort_unstable();
  assert_eq!(got, ["default", "w0", "w1", "w2", "w3", "w4", "w5"]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn concurrent_merges_into_one_workspace_keep_both_changes() {
  let tmp = tempfile::tempdir().unwrap();
  let root = tmp.path().join("repo");
  fs::create_dir_all(&root).unwrap();
  write(&root, "a.txt", "a");
  write(&root, "b.txt", "b");
  let w1 = jj::add(&root, "w1", None).await.unwrap();
  let w2 = jj::add(&root, "w2", None).await.unwrap();
  write(&w1.path, "a.txt", "a-w1");
  write(&w2.path, "b.txt", "b-w2");
  jj::status(&w1.path).await.unwrap();
  jj::status(&w2.path).await.unwrap();
  let root_w1 = root.clone();
  let root_w2 = root.clone();
  let first = std::thread::spawn(move || {
    let runtime = tokio::runtime::Builder::new_current_thread()
      .enable_all()
      .build()
      .unwrap();
    runtime.block_on(jj::merge(&root_w1, "w1"))
  });
  let second = std::thread::spawn(move || {
    let runtime = tokio::runtime::Builder::new_current_thread()
      .enable_all()
      .build()
      .unwrap();
    runtime.block_on(jj::merge(&root_w2, "w2"))
  });
  first.join().unwrap().unwrap();
  second.join().unwrap().unwrap();
  assert_eq!(fs::read_to_string(root.join("a.txt")).unwrap(), "a-w1");
  assert_eq!(fs::read_to_string(root.join("b.txt")).unwrap(), "b-w2");
}
