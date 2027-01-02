use super::*;

/// Run `git <args>` in `dir` (a throwaway repository: identity set
/// here, the user's and system's git config ignored, so their signing
/// settings never reach it), outside any repository the test runs in.
fn run(dir: &Path, args: &[&str]) -> String {
  let output = std::process::Command::new("git")
    .args([
      "-c",
      "user.name=Test",
      "-c",
      "user.email=test@example.com",
      "-c",
      "init.defaultBranch=main",
      "-c",
      "core.hooksPath=/dev/null",
    ])
    .args(args)
    .current_dir(dir)
    .env("GIT_CONFIG_GLOBAL", "/dev/null")
    .env("GIT_CONFIG_NOSYSTEM", "1")
    .env_remove("GIT_DIR")
    .env_remove("GIT_WORK_TREE")
    .env_remove("GIT_INDEX_FILE")
    .env_remove("GIT_COMMON_DIR")
    .output()
    .unwrap();
  assert!(output.status.success(), "git {args:?}: {output:?}");
  String::from_utf8(output.stdout).unwrap().trim().to_owned()
}

fn words(script: &str) -> Option<GitCommand> {
  GitCommand::of(&eukhe_shell::literal_command(script)?)
}

async fn record_of(dir: &Path, script: &str) -> Option<GitStep> {
  record(script, dir)
    .await
    .unwrap()
    .map(|record| from_json(&record).unwrap())
}

async fn seen_of(step: &GitStep) -> Seen {
  seen(to_json(step).unwrap()).await
}

fn spec(src: &str, dst: Option<&str>) -> Refspec {
  Refspec {
    src: src.to_owned(),
    dst: dst.map(str::to_owned),
  }
}

#[test]
fn only_one_plain_push_or_commit_is_a_git_step() {
  let push = |remote: Option<&str>, refspec| {
    Some(GitCommand::Push {
      remote: remote.map(str::to_owned),
      refspec,
    })
  };
  let commit = |message: Option<&str>| {
    Some(GitCommand::Commit {
      message: message.map(str::to_owned),
    })
  };
  assert_eq!(
    [
      "git push",
      "git push -u origin main",
      "git push origin HEAD:refs/heads/topic",
      "git push origin +main",
      "git push --force origin main",
      "git push origin :main",
      "git push origin main topic",
      "git commit -m 'one two'",
      "git commit -am x",
      "git commit -mx --message=y",
      "git commit -a",
      "git commit -F msg -m x",
      "git commit --fixup=HEAD",
      "git push && git commit -m x",
      "git status",
    ]
    .map(words),
    [
      push(None, None),
      push(Some("origin"), Some(spec("main", None))),
      push(Some("origin"), Some(spec("HEAD", Some("refs/heads/topic")))),
      push(Some("origin"), Some(spec("main", None))),
      push(Some("origin"), Some(spec("main", None))),
      None,
      None,
      commit(Some("one two")),
      commit(Some("x")),
      commit(Some("x\n\ny")),
      commit(None),
      commit(None),
      commit(None),
      None,
      None,
    ]
  );
}

#[tokio::test]
async fn a_commit_landed_when_head_is_its_commit() {
  let dir = tempfile::tempdir().unwrap();
  let repo = std::fs::canonicalize(dir.path()).unwrap();
  run(&repo, &["init", "-q"]);
  std::fs::write(repo.join("a"), "a").unwrap();
  run(&repo, &["add", "a"]);
  let first = record_of(&repo, "git commit -m one").await;
  assert_eq!(
    first,
    Some(GitStep::Commit {
      repo: repo.clone(),
      head: None,
      message: Some("one".to_owned()),
    })
  );
  let first = first.unwrap();
  let unborn = seen_of(&first).await;
  run(&repo, &["commit", "-q", "-m", "one  \n"]);
  let rooted = seen_of(&first).await;
  let root = run(&repo, &["rev-parse", "HEAD"]);
  let second = record_of(&repo, "git commit --allow-empty -m two")
    .await
    .unwrap();
  let other = GitStep::Commit {
    repo: repo.clone(),
    head: Some(root.clone()),
    message: Some("other".to_owned()),
  };
  let any_message = GitStep::Commit {
    repo: repo.clone(),
    head: Some(root.clone()),
    message: None,
  };
  let before = [seen_of(&second).await, seen_of(&any_message).await];
  run(&repo, &["commit", "-q", "--allow-empty", "-m", "two"]);
  assert_eq!(
    [
      unborn,
      rooted,
      before[0],
      before[1],
      seen_of(&first).await,
      seen_of(&second).await,
      seen_of(&other).await,
      seen_of(&any_message).await,
    ],
    [
      Seen::Dark,
      Seen::Landed,
      Seen::Dark,
      Seen::Dark,
      Seen::Dark,
      Seen::Landed,
      Seen::Dark,
      Seen::Landed,
    ]
  );
}

#[tokio::test]
async fn a_push_landed_when_its_remote_tracking_branch_holds_its_commit() {
  let dir = tempfile::tempdir().unwrap();
  let root = std::fs::canonicalize(dir.path()).unwrap();
  let (remote, repo) = (root.join("remote.git"), root.join("repo"));
  std::fs::create_dir(&remote).unwrap();
  std::fs::create_dir(&repo).unwrap();
  run(&remote, &["init", "-q", "--bare"]);
  run(&repo, &["init", "-q"]);
  run(
    &repo,
    &["remote", "add", "origin", remote.to_str().unwrap()],
  );
  run(&repo, &["commit", "-q", "--allow-empty", "-m", "one"]);
  run(&repo, &["tag", "v1"]);
  let sha = run(&repo, &["rev-parse", "HEAD"]);
  let push = |branch: &str| {
    Some(GitStep::Push {
      repo: repo.clone(),
      remote: "origin".to_owned(),
      branch: branch.to_owned(),
      sha: sha.clone(),
    })
  };
  let records = [
    record_of(&repo, "git push origin main").await,
    record_of(&repo, "git push").await,
    record_of(&repo, "git push origin HEAD:refs/heads/topic").await,
    record_of(&repo, "git push origin v1").await,
    record_of(&repo, "git push elsewhere main").await,
    record_of(&root, "git push origin main").await,
  ];
  assert_eq!(
    records,
    [push("main"), push("main"), push("topic"), None, None, None]
  );
  let main = push("main").unwrap();
  let before = seen_of(&main).await;
  run(&repo, &["push", "-q", "origin", "main"]);
  assert_eq!(
    [
      before,
      seen_of(&main).await,
      seen_of(&push("topic").unwrap()).await,
      seen(JsonValue::from(serde_json::json!({ "git": "other" }))).await,
    ],
    [Seen::Dark, Seen::Landed, Seen::Dark, Seen::Dark]
  );
}
