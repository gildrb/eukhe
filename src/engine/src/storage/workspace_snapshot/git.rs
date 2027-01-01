use std::collections::HashSet;
use std::path::{Path, PathBuf};

use super::SnapshotError;

const MAX_STATUS_OUTPUT_BYTES: usize = 32 * 1024 * 1024;

const MAX_STDERR_BYTES: usize = 64 * 1024;

const GITLINK_MODE: &str = "160000";

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum StatusEntry {
  Tracked {
    path: String,
    xy: String,
    gitlink: bool,
  },
  Untracked {
    path: String,
  },
}

impl StatusEntry {
  pub(crate) fn path(&self) -> &str {
    let (StatusEntry::Tracked { path, .. } | StatusEntry::Untracked { path }) = self;
    path
  }
}

#[derive(Clone, Debug)]
pub(crate) struct GitStatus {
  pub(crate) head_commit: Option<String>,
  pub(crate) entries: Vec<StatusEntry>,
}

pub(crate) async fn resolve_worktree_root(
  dir: &Path,
  timeout_ms: u64,
) -> Result<PathBuf, SnapshotError> {
  let output = run_git(&["rev-parse", "--show-toplevel"], dir, timeout_ms).await?;
  let top = String::from_utf8(output)
    .map_err(|error| SnapshotError::Git {
      detail: format!("git rev-parse output is not UTF-8: {error}"),
    })?
    .trim_end()
    .to_string();
  if top.is_empty() {
    return Err(SnapshotError::Git {
      detail: "git rev-parse returned no worktree root".to_string(),
    });
  }
  Ok(PathBuf::from(top))
}

pub(crate) async fn read_worktree_status(
  root: &Path,
  timeout_ms: u64,
) -> Result<GitStatus, SnapshotError> {
  let output = run_git(
    &[
      "--no-optional-locks",
      "status",
      "--porcelain=v2",
      "-z",
      "--branch",
      "--no-renames",
      "--untracked-files=all",
    ],
    root,
    timeout_ms,
  )
  .await?;
  parse_status(&output)
}

pub(crate) fn git_command(args: &[&str], cwd: &Path) -> tokio::process::Command {
  const GIT_SELECTION_VARS: [&str; 7] = [
    "GIT_DIR",
    "GIT_WORK_TREE",
    "GIT_INDEX_FILE",
    "GIT_OBJECT_DIRECTORY",
    "GIT_ALTERNATE_OBJECT_DIRECTORIES",
    "GIT_COMMON_DIR",
    "GIT_NAMESPACE",
  ];
  let mut command = tokio::process::Command::new("git");
  command
    .args(eukhe_shell::GIT_UNTRUSTED_REPO_ARGS)
    .args(args)
    .current_dir(cwd)
    .env("LC_ALL", "C");
  for variable in GIT_SELECTION_VARS {
    command.env_remove(variable);
  }
  command
}

async fn run_git(args: &[&str], cwd: &Path, timeout_ms: u64) -> Result<Vec<u8>, SnapshotError> {
  let mut command = git_command(args, cwd);
  let mut child = command
    .stdin(std::process::Stdio::null())
    .stdout(std::process::Stdio::piped())
    .stderr(std::process::Stdio::piped())
    .kill_on_drop(true)
    .spawn()
    .map_err(|error| SnapshotError::Git {
      detail: format!("failed to spawn git: {error}"),
    })?;
  let stdout_pipe = child.stdout.take();
  let stderr_pipe = child.stderr.take();
  let drain_and_wait = async {
    let wait = async {
      child.wait().await.map_err(|error| SnapshotError::Git {
        detail: format!("failed to reap git: {error}"),
      })
    };
    let stdout = read_pipe_capped(stdout_pipe, MAX_STATUS_OUTPUT_BYTES);
    let stderr = read_pipe_capped(stderr_pipe, MAX_STDERR_BYTES);
    let (status, (stdout, stdout_truncated), (stderr, stderr_truncated)) =
      tokio::join!(wait, stdout, stderr);
    let status = status?;
    if !status.success() {
      let mut detail = String::from_utf8_lossy(&stderr).trim().to_string();
      if detail.is_empty() {
        detail = format!("git exited with status {status}");
      }
      if detail.contains("not a git repository") || detail.contains("must be run in a work tree") {
        return Err(SnapshotError::NotAWorktree {
          path: cwd.to_path_buf(),
          detail,
        });
      }
      return Err(SnapshotError::Git { detail });
    }
    if stdout_truncated || stderr_truncated {
      return Err(SnapshotError::Git {
        detail: format!("git {} output exceeded its cap", args.join(" ")),
      });
    }
    Ok(stdout)
  };
  tokio::time::timeout(
    tokio::time::Duration::from_millis(timeout_ms.max(1)),
    drain_and_wait,
  )
  .await
  .map_err(|_| SnapshotError::Git {
    detail: format!("git {} timed out after {timeout_ms}ms", args.join(" ")),
  })?
}

pub(crate) async fn read_pipe_capped<R: tokio::io::AsyncRead + Unpin>(
  mut pipe: Option<R>,
  cap: usize,
) -> (Vec<u8>, bool) {
  use tokio::io::AsyncReadExt;
  let mut kept: Vec<u8> = Vec::new();
  let mut truncated = false;
  if let Some(pipe) = pipe.as_mut() {
    let mut chunk = vec![0u8; 16 * 1024];
    loop {
      match pipe.read(&mut chunk).await {
        Ok(0) => break,
        Ok(read) => {
          let room = cap.saturating_sub(kept.len());
          kept.extend_from_slice(&chunk[..read.min(room)]);
          if read > room {
            truncated = true;
          }
        }
        Err(_) => {
          truncated = true;
          break;
        }
      }
    }
  }
  (kept, truncated)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct HeadTreeEntry {
  pub(crate) path: String,
  pub(crate) mode: String,
  pub(crate) gitlink: bool,
  pub(crate) skip_worktree: bool,
  pub(crate) oid: String,
}

pub(crate) async fn read_head_tree(
  root: &Path,
  commit: &str,
  timeout_ms: u64,
) -> Result<Vec<HeadTreeEntry>, SnapshotError> {
  let output = run_git(&["ls-tree", "-r", "-z", commit], root, timeout_ms).await?;
  let index = run_git(&["ls-files", "-t", "-z"], root, timeout_ms).await?;
  let skip_worktree: HashSet<&str> = records(&index, "ls-files")?
    .filter_map(|record| record.strip_prefix("S "))
    .collect();
  parse_head_tree(&output, &skip_worktree)
}

fn records<'a>(
  output: &'a [u8],
  command: &str,
) -> Result<impl Iterator<Item = &'a str>, SnapshotError> {
  let Ok(text) = std::str::from_utf8(output) else {
    return Err(::core::convert::Into::into(
      SnapshotError::MalformedStatus {
        detail: format!("{command} output is not UTF-8"),
      },
    ));
  };
  Ok(text.split('\0').filter(|record| !record.is_empty()))
}

fn parse_head_tree(
  output: &[u8],
  skip_worktree: &HashSet<&str>,
) -> Result<Vec<HeadTreeEntry>, SnapshotError> {
  let mut entries = Vec::new();
  for record in records(output, "ls-tree")? {
    let Some((meta, path)) = record.split_once('\t') else {
      return Err(SnapshotError::MalformedStatus {
        detail: format!("unrecognized ls-tree record {record:?}"),
      });
    };
    let mut fields = meta.split(' ');
    let (Some(mode), Some(kind), Some(oid)) = (fields.next(), fields.next(), fields.next()) else {
      return Err(SnapshotError::MalformedStatus {
        detail: format!("malformed ls-tree metadata {meta:?}"),
      });
    };
    if path.is_empty() {
      return Err(SnapshotError::MalformedStatus {
        detail: format!("empty ls-tree path for {meta:?}"),
      });
    }
    entries.push(HeadTreeEntry {
      path: path.to_string(),
      mode: mode.to_string(),
      gitlink: kind == "commit",
      skip_worktree: skip_worktree.contains(path),
      oid: oid.to_string(),
    });
  }
  entries.sort_by(|a, b| a.path.cmp(&b.path));
  Ok(entries)
}

pub(crate) fn parse_status(output: &[u8]) -> Result<GitStatus, SnapshotError> {
  let mut head_commit = None;
  let mut entries = Vec::new();
  for record in records(output, "status")? {
    if let Some(oid) = record.strip_prefix("# branch.oid ") {
      if oid != "(initial)" {
        head_commit = Some(oid.to_string());
      }
      continue;
    }
    if record.starts_with('#') || record.starts_with("! ") {
      continue;
    }
    if let Some(path) = record.strip_prefix("? ") {
      entries.push(StatusEntry::Untracked {
        path: path.to_string(),
      });
      continue;
    }
    if record.starts_with("1 ") || record.starts_with("u ") {
      entries.push(parse_tracked_record(record)?);
      continue;
    }
    return Err(SnapshotError::MalformedStatus {
      detail: format!("unrecognized status record {record:?}"),
    });
  }
  entries.sort_by(|a, b| a.path().cmp(b.path()));
  Ok(GitStatus {
    head_commit,
    entries,
  })
}

fn parse_tracked_record(record: &str) -> Result<StatusEntry, SnapshotError> {
  let malformed = |detail: String| SnapshotError::MalformedStatus {
    detail: format!("malformed status record {record:?}: {detail}"),
  };
  let (field_count, gitlink_modes) = if record.starts_with("u ") {
    (11, 5..=6)
  } else {
    (9, 4..=5)
  };
  let fields: Vec<&str> = record.splitn(field_count, ' ').collect();
  if fields.len() != field_count {
    return Err(malformed(format!(
      "expected {field_count} fields, found {}",
      fields.len()
    )));
  }
  let xy = fields[1];
  let path = fields[field_count - 1];
  if xy.len() != 2 || !xy.is_ascii() {
    return Err(malformed(format!("bad XY field {xy:?}")));
  }
  if path.is_empty() {
    return Err(malformed("empty path".to_string()));
  }
  let gitlink = fields[gitlink_modes].contains(&GITLINK_MODE);
  Ok(StatusEntry::Tracked {
    path: path.to_string(),
    xy: xy.to_string(),
    gitlink,
  })
}
