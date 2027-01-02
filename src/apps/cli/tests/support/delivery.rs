use std::fs;
use std::path::Path;
use std::process::{Command, Output};

use anyhow::{ensure, Result};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

pub(super) fn git(dir: &Path, args: &[&str]) -> Result<Output> {
  let output = Command::new("git")
    .current_dir(dir)
    .env("GIT_CONFIG_NOSYSTEM", "1")
    .env("GIT_CONFIG_GLOBAL", "/dev/null")
    .env("GIT_ALLOW_PROTOCOL", "file")
    .args(args)
    .output()?;
  Ok(output)
}

pub(super) fn checked(dir: &Path, args: &[&str]) -> Result<String> {
  let output = git(dir, args)?;
  ensure!(
    output.status.success(),
    "{}",
    String::from_utf8_lossy(&output.stderr)
  );
  Ok(String::from_utf8(output.stdout)?.trim().to_owned())
}

pub(super) fn local_pair(root: &Path) -> Result<(String, String)> {
  checked(root, &["init", "--bare", "-b", "main", "receiver"])?;
  checked(root, &["init", "-b", "main", "repository"])?;
  let repo = root.join("repository");
  let destination = root
    .join("receiver")
    .into_os_string()
    .into_string()
    .map_err(|_| anyhow::anyhow!("invalid temporary path"))?;
  checked(&repo, &["remote", "add", "origin", &destination])?;
  checked(
    &repo,
    &[
      "-c",
      "user.name=Verifier",
      "-c",
      "user.email=test@example.invalid",
      "commit",
      "--allow-empty",
      "-m",
      "candidate",
    ],
  )?;
  Ok((checked(&repo, &["rev-parse", "HEAD"])?, destination))
}

pub(super) fn review(transaction: &Value) -> Value {
  json!({
    "transaction": transaction,
    "acceptance": {
      "state": 35, "revision": 1, "claimed": false, "tries": 0, "maxReturns": 1,
      "label": "checks_passed_unconfined",
      "lastEnd": {"at": 35, "endedAt": 10, "label": "checks_passed_unconfined"},
      "checks": [{
        "spec": {"kind": "command", "command": "make check", "strength": 100},
        "result": {"at": 35, "judgedAt": 6, "verdict": "confirmed", "summary": "ok", "evidence": "exit 0"},
        "strength": {"at": 35, "measuredAt": 7, "caught": 1, "ran": 1, "planned": 1}
      }],
      "attacks": [{"at": 35, "attackedAt": 9, "outcome": "clean", "note": "tested"}]
    }
  })
}

pub(super) fn approve(dir: &Path, assessment: &Value) -> Result<()> {
  let contents = serde_json::to_vec(assessment)?;
  let digest = format!("{:x}", Sha256::digest(&contents));
  fs::write(dir.join("review.json"), contents)?;
  fs::write(
    dir.join("approval.json"),
    serde_json::to_vec(&json!({"authorized":true,"reviewSha256":digest}))?,
  )?;
  Ok(())
}
