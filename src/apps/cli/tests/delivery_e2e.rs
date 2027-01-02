#[path = "support/delivery.rs"]
mod fixture;

use fixture::{approve, checked, git, local_pair, review};
use std::fs;
use std::os::fd::OwnedFd;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixStream;
use std::process::{Command, Stdio};

use anyhow::Result;
use serde_json::json;

#[test]
fn publication_refuses_direct_input_and_a_worker_hosted_socket() -> Result<()> {
  let home = tempfile::tempdir()?;
  let root = home.path();
  eukhe_platform::restrict_dir(root)?;
  let (commit, destination) = local_pair(root)?;
  let action = json!({"action":"push","commit":commit,"destinations":[destination]});
  approve(root, &review(&action))?;
  let file = root.join("request");
  fs::write(&file, serde_json::to_vec(&action)?)?;
  let (client, server) = UnixStream::pair()?;
  serde_json::to_writer(&client, &action)?;
  client.shutdown(std::net::Shutdown::Write)?;
  for input in [
    Stdio::from(fs::File::open(file)?),
    Stdio::from(OwnedFd::from(server)),
  ] {
    let result = Command::new(env!("CARGO_BIN_EXE_eukhe-delivery"))
      .arg(root)
      .stdin(input)
      .output()?;
    assert!(!result.status.success());
  }
  assert_eq!(checked(&root.join("receiver"), &["for-each-ref"])?, "");
  Ok(())
}

#[test]
fn receiver_rejects_an_ordinary_push_without_exact_reviewed_ref_update() -> Result<()> {
  let home = tempfile::tempdir()?;
  let root = home.path();
  let (commit, _) = local_pair(root)?;
  let repo = root.join("repository");
  let receiver = root.join("receiver");
  let state = receiver.join("hooks/eukhe-delivery");
  eukhe_platform::perms::create_dir_all_private(&state)?;
  let hook = receiver.join("hooks/pre-receive");
  fs::write(
    &hook,
    format!(
      "#!/bin/sh\nexec '{}' receive\n",
      env!("CARGO_BIN_EXE_eukhe-delivery").replace('\'', "'\\''")
    ),
  )?;
  fs::set_permissions(&hook, fs::Permissions::from_mode(0o755))?;
  let push = ["push", "origin", "HEAD:refs/heads/main"];
  assert!(!git(&repo, &push)?.status.success());
  let action = json!({"action":"receive", "before":"0".repeat(commit.len()), "commit":commit, "reference":"refs/heads/main"});
  let mut failed = review(&action);
  failed["acceptance"]["checks"][0]["result"]["verdict"] = json!("refuted");
  approve(&state, &failed)?;
  assert!(!git(&repo, &push)?.status.success());
  approve(&state, &review(&action))?;
  assert!(!git(
    &repo,
    &[
      "push",
      "origin",
      "HEAD:refs/heads/main",
      "HEAD:refs/heads/extra"
    ]
  )?
  .status
  .success());
  assert!(!git(&repo, &["push", "origin", "HEAD:refs/heads/other"])?
    .status
    .success());
  assert_eq!(checked(&receiver, &["for-each-ref"])?, "");
  checked(&repo, &push)?;
  assert_eq!(checked(&receiver, &["rev-parse", "main"])?, commit);
  Ok(())
}
