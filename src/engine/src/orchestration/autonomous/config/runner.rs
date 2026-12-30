use std::path::{Path, PathBuf};
use std::pin::Pin;

use sha2::{Digest, Sha256};

use eukhe_platform::subprocess::{signal_process_group, Signal};

use crate::storage::workspace_snapshot::{file_digest, git};

const MAX_CHILD_PROCESS_OUTPUT_CHARS: usize = 1024 * 1024;
const SNAPSHOT_TIMEOUT_MS: u64 = 10_000;

pub type GateRunFuture<'a> =
  Pin<Box<dyn std::future::Future<Output = anyhow::Result<ChildProcessResult>> + Send + 'a>>;
pub type SnapshotFuture<'a> =
  Pin<Box<dyn std::future::Future<Output = Option<GitWorktreeSnapshot>> + Send + 'a>>;

pub trait GateCommandRunner: Send + Sync {
  fn run_gate(&self, command: &str, timeout_ms: u64) -> GateRunFuture<'_>;

  fn capture_snapshot(&self) -> SnapshotFuture<'_> {
    Box::pin(async { None })
  }
}

#[derive(Debug, Clone)]
pub struct ShellGateRunner {
  cwd: PathBuf,
}

impl ShellGateRunner {
  pub fn new(cwd: impl Into<PathBuf>) -> Self {
    Self { cwd: cwd.into() }
  }
}

impl GateCommandRunner for ShellGateRunner {
  fn run_gate(&self, command: &str, timeout_ms: u64) -> GateRunFuture<'_> {
    let command = command.to_string();
    let cwd = &self.cwd;
    Box::pin(async move { run_gate_command(&command, cwd, Some(timeout_ms)).await })
  }

  fn capture_snapshot(&self) -> SnapshotFuture<'_> {
    let cwd = &self.cwd;
    Box::pin(async move { capture_git_worktree_snapshot(cwd).await })
  }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct ChildProcessResult {
  pub status: Option<i32>,
  pub stdout: String,
  pub stderr: String,
  pub error: Option<String>,
  pub timed_out: bool,
  pub output_truncated: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct GitWorktreeSnapshot {
  pub status: String,
  pub diff: String,
  pub untracked_hash: String,
}

pub async fn capture_git_worktree_snapshot(cwd: &Path) -> Option<GitWorktreeSnapshot> {
  if !cwd.is_dir() {
    return None;
  }
  let status = run_git(
    &[
      "--no-optional-locks",
      "status",
      "--porcelain=v1",
      "-z",
      "-uall",
      "--no-renames",
      "--",
      ".",
    ],
    cwd,
  )
  .await?;
  let diff = run_git(
    &[
      "--no-optional-locks",
      "diff",
      "--no-ext-diff",
      "--no-textconv",
      "HEAD",
      "--",
      ".",
    ],
    cwd,
  )
  .await?;
  let paths = untracked_paths_from_status(&status);
  let untracked_hash = if paths.is_empty() {
    format!("{:x}", Sha256::digest([]))
  } else {
    let root = git::resolve_worktree_root(cwd, SNAPSHOT_TIMEOUT_MS)
      .await
      .ok()?;
    tokio::task::spawn_blocking(move || hash_untracked_files(&root, paths))
      .await
      .ok()?
  };
  Some(GitWorktreeSnapshot {
    status,
    diff,
    untracked_hash,
  })
}

async fn run_git(args: &[&str], cwd: &Path) -> Option<String> {
  let result = run_child_process(git::git_command(args, cwd), Some(SNAPSHOT_TIMEOUT_MS))
    .await
    .ok()?;
  if result.status != Some(0) || result.output_truncated {
    return None;
  }
  Some(result.stdout)
}

fn hash_untracked_files(cwd: &Path, paths: Vec<String>) -> String {
  let mut aggregate = Sha256::new();
  for path in paths {
    aggregate.update(path.as_bytes());
    aggregate.update([0]);
    aggregate.update(hash_untracked_path(&cwd.join(path)).as_bytes());
    aggregate.update([0]);
  }
  format!("{:x}", aggregate.finalize())
}

fn untracked_paths_from_status(status: &str) -> Vec<String> {
  let mut paths: Vec<String> = status
    .split('\0')
    .filter(|entry| entry.starts_with("?? "))
    .map(|entry| entry[3..].to_string())
    .collect();
  paths.sort();
  paths
}

fn hash_untracked_path(path: &Path) -> String {
  let Ok(metadata) = std::fs::symlink_metadata(path) else {
    return "missing".to_string();
  };
  if metadata.file_type().is_symlink() {
    let target = std::fs::read_link(path).map_or_else(
      |error| error.to_string(),
      |target| target.to_string_lossy().to_string(),
    );
    return format!("symlink:{target}");
  }
  if !metadata.is_file() {
    return format!(
      "other:{}:{}",
      metadata.len(),
      metadata
        .modified()
        .ok()
        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |duration| duration.as_millis())
    );
  }
  match file_digest(path, 64 * 1024) {
    Ok(digest) => format!("file:{digest:x}"),
    Err(error) => format!("error:{error}"),
  }
}

struct GateChild(tokio::process::Child);

impl Drop for GateChild {
  fn drop(&mut self) {
    if let Some(group) = self.0.id().and_then(|pid| i32::try_from(pid).ok()) {
      let _gone = signal_process_group(group, Signal::Kill);
    }
  }
}

async fn run_child_process(
  mut command: tokio::process::Command,
  timeout_ms: Option<u64>,
) -> anyhow::Result<ChildProcessResult> {
  let child = command
    .stdin(std::process::Stdio::null())
    .stdout(std::process::Stdio::piped())
    .stderr(std::process::Stdio::piped())
    .process_group(0)
    .kill_on_drop(true)
    .spawn()?;
  let mut child = GateChild(child);
  let mut result = ChildProcessResult::default();
  let run = Box::pin(async {
    let (stdout, stderr) = tokio::join!(
      read_pipe_capped(child.0.stdout.take(), &mut result.stdout),
      read_pipe_capped(child.0.stderr.take(), &mut result.stderr),
    );
    result.output_truncated = stdout? | stderr?;
    child.0.wait().await
  });
  if let Some(ms) = timeout_ms {
    match tokio::time::timeout(tokio::time::Duration::from_millis(ms.max(1)), run).await {
      Ok(status) => result.status = status?.code(),
      Err(_) => result.timed_out = true,
    }
  } else {
    result.status = run.await?.code();
  }
  Ok(result)
}

pub async fn run_gate_command(
  command: &str,
  cwd: &Path,
  timeout_ms: Option<u64>,
) -> anyhow::Result<ChildProcessResult> {
  let mut shell = tokio::process::Command::new("bash");
  shell.args(["-c", command]).current_dir(cwd);
  run_child_process(shell, timeout_ms).await
}

async fn read_pipe_capped<R: tokio::io::AsyncRead + Unpin>(
  mut pipe: Option<R>,
  kept: &mut String,
) -> std::io::Result<bool> {
  use tokio::io::AsyncReadExt;
  let mut truncated = false;
  let mut buffer = [0u8; 8192];
  if let Some(pipe) = pipe.as_mut() {
    loop {
      let read = pipe.read(&mut buffer).await?;
      if read == 0 {
        break;
      }
      if !truncated {
        let chunk = String::from_utf8_lossy(&buffer[..read]);
        let remaining = MAX_CHILD_PROCESS_OUTPUT_CHARS - kept.len();
        truncated = chunk.len() > remaining;
        kept.push_str(&chunk[..chunk.floor_char_boundary(remaining)]);
      }
    }
  }
  Ok(truncated)
}

#[cfg(test)]
#[path = "runner_tests.rs"]
mod tests;
