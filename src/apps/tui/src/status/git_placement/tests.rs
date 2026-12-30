use super::*;

fn write(path: &Path, text: &str) {
  std::fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
  std::fs::write(path, text).expect("write");
}

#[test]
fn a_checkout_reports_its_branch_from_any_subdirectory() {
  let temp = tempfile::tempdir().expect("tempdir");
  let repo = temp.path().join("proj");
  write(&repo.join(".git/HEAD"), "ref: refs/heads/main\n");
  let nested = repo.join("src/deep");
  std::fs::create_dir_all(&nested).expect("mkdir");
  assert_eq!(
    probe(&nested),
    Some(GitPlacement {
      branch: Some("main".to_string()),
      worktree: None,
    })
  );
}

#[test]
fn a_detached_head_reports_the_short_commit_id() {
  let temp = tempfile::tempdir().expect("tempdir");
  write(
    &temp.path().join(".git/HEAD"),
    "0123456789abcdef0123456789abcdef01234567\n",
  );
  assert_eq!(
    probe(temp.path()),
    Some(GitPlacement {
      branch: Some("0123456".to_string()),
      worktree: None,
    })
  );
}

#[test]
fn a_linked_worktree_names_its_project_and_itself() {
  let temp = tempfile::tempdir().expect("tempdir");
  let common = temp.path().join("eukhe/.git");
  let git_dir = common.join("worktrees/eukhe-CLI");
  write(&common.join("HEAD"), "ref: refs/heads/main\n");
  write(&git_dir.join("HEAD"), "ref: refs/heads/CLI\n");
  write(&git_dir.join("commondir"), "../..\n");
  let worktree = temp.path().join("eukhe-CLI");
  write(
    &worktree.join(".git"),
    &format!("gitdir: {}\n", git_dir.display()),
  );
  assert_eq!(
    probe(&worktree),
    Some(GitPlacement {
      branch: Some("CLI".to_string()),
      worktree: Some(LinkedWorktree {
        project: "eukhe".to_string(),
        name: "eukhe-CLI".to_string(),
      }),
    })
  );
}

#[test]
fn a_directory_outside_any_repository_has_no_placement() {
  let temp = tempfile::tempdir().expect("tempdir");
  assert_eq!(probe(temp.path()), None);
}
