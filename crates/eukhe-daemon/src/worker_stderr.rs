use std::fs::File;
use std::io::{Read as _, Seek as _, SeekFrom};
use std::path::{Path, PathBuf};

use anyhow::{anyhow, Context, Result};

/// The stderr tail attached to not-ready launch failures (Codex
/// `STDERR_LOG_TAIL_BYTES`).
const TAIL_BYTES: u64 = 4096;

/// How many worker stderr logs the daemon retains (the spawn-time prune
/// cap; see the module docs for the full retention rule).
const RETAINED_FILES: usize = 64;

/// Logs younger than this are never prune targets: a launch's log must
/// survive from its spawn until the launch settles (the probe and auth
/// fit inside the launch budget — the 30s default and the e2e
/// override), so one concurrent spawn's
/// prune cannot unlink another's fresh log.
const PRUNE_PROTECTION_SECS: u64 = 120;

/// The worker's stderr log: `worker-<id>.stderr.log` under the daemon's
/// logs dir, the existing state-dir convention the supervisor's own log
/// uses.
pub(crate) fn log_path(agent_dir: &Path, worker_id: &str) -> PathBuf {
  crate::paths::logs_dir(agent_dir).join(format!("worker-{worker_id}.stderr.log"))
}

/// Open the worker's stderr log for a spawn: the file is created (or
/// truncated from a previous launch) so the child starts with an empty
/// log, then the logs dir is pruned to the retention cap. The caller
/// hands the file to the child as its `Stdio::stderr`.
///
/// # Errors
///
/// Returns an error when the logs dir cannot be created or the file
/// cannot be opened for writing: the daemon owns durable state, so a
/// worker whose stderr cannot be captured does not launch detached with
/// its diagnostics silently lost (the Codex `open_stderr_log` rule).
pub(crate) fn open_for_spawn(log_path: &Path) -> Result<File> {
  let logs_dir = log_path
    .parent()
    .context("worker stderr log has no parent dir")?;
  crate::paths::ensure_dir(logs_dir)?;
  let file = std::fs::OpenOptions::new()
    .create(true)
    .truncate(true)
    .write(true)
    .open(log_path)
    .with_context(|| format!("open worker stderr log {}", log_path.display()))?;
  prune_retained(logs_dir, log_path, worker_stderr_log_name);
  Ok(file)
}

/// Keep only the newest [`RETAINED_FILES`] logs whose name `matches` (by
/// modified time) and delete the rest: worker ids are minted per launch
/// and socket paths accumulate, so without the prune every session a
/// daemon ever hosted would leave a log behind. Returns the deletion count.
/// The just-opened log (`keep`) is spared if coarse-mtime ties sort it
/// into the deletion window: the child holds its descriptor, but a later
/// tail read opens by pathname. Logs younger than
/// [`PRUNE_PROTECTION_SECS`] are never prune targets either: concurrent
/// launches each know only their own `keep`, so only their age protects
/// one spawn's fresh log from another spawn's prune. Deletion of the rest
/// is best-effort (a live worker's file may be open; an unlinked file
/// keeps receiving the child's writes until it exits).
fn prune_retained(logs_dir: &Path, keep: &Path, matches: impl Fn(&str) -> bool) -> usize {
  let Ok(entries) = std::fs::read_dir(logs_dir) else {
    return 0;
  };
  let mut logs: Vec<(std::time::SystemTime, PathBuf)> = entries
    .filter_map(std::result::Result::ok)
    .map(|entry| entry.path())
    .filter(|path| {
      path
        .file_name()
        .and_then(|name| name.to_str())
        .is_some_and(&matches)
    })
    .filter_map(|path| {
      let modified = std::fs::metadata(&path).and_then(|m| m.modified()).ok()?;
      let fresh = modified.elapsed().map_or(true, |age| {
        age < std::time::Duration::from_secs(PRUNE_PROTECTION_SECS)
      });
      if fresh {
        return None;
      }
      Some((modified, path))
    })
    .collect();
  if logs.len() <= RETAINED_FILES {
    return 0;
  }
  logs.sort_by_key(|(modified, _)| *modified);
  let excess = logs.len() - RETAINED_FILES;
  let mut deleted = 0;
  for (_, path) in &logs {
    if deleted == excess {
      break;
    }
    if path == keep {
      continue;
    }
    let _ = std::fs::remove_file(path);
    deleted += 1;
  }
  deleted
}

fn worker_stderr_log_name(name: &str) -> bool {
  name.starts_with("worker-") && name.ends_with(".stderr.log")
}

/// A per-socket supervisor log (`<socket-name>.<hash8>.log`, see
/// [`crate::paths::daemon_log_path`]) or its one rotated generation.
fn socket_log_name(name: &str) -> bool {
  let stem = name
    .strip_suffix(".log.1")
    .or_else(|| name.strip_suffix(".log"))
    .unwrap_or("");
  stem
    .rsplit_once('.')
    .is_some_and(|(_, hash)| hash.len() == 8 && hash.bytes().all(|b| b.is_ascii_hexdigit()))
}

/// The boot prune of supervisor logs left by other socket paths: the
/// newest [`RETAINED_FILES`] stay, and this supervisor's own log is spared.
/// Returns the deletion count.
pub(crate) fn prune_socket_logs(agent_dir: &Path, socket_path: &Path) -> usize {
  let keep = crate::paths::daemon_log_path(socket_path, agent_dir);
  prune_retained(&crate::paths::logs_dir(agent_dir), &keep, socket_log_name)
}

/// Read the last [`TAIL_BYTES`] of a worker stderr log, dropping the
/// leading partial line when the file is larger than the tail so the tail
/// starts on a line boundary (the Codex `read_log_tail` shape). The read
/// itself is bounded: the not-ready error can fire while the worker is
/// still running (the auth-budget arm), and an unbounded read would let
/// the worker's ongoing stderr output grow the tail past the cap. Returns
/// `Ok(None)` for a missing or empty log.
///
/// # Errors
///
/// Returns an error when the log cannot be opened, inspected, or read and
/// it exists.
fn read_tail(path: &Path) -> Result<Option<String>> {
  let mut file = match File::open(path) {
    Ok(file) => file,
    Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
    Err(error) => {
      return Err(error).with_context(|| format!("open worker stderr log {}", path.display()));
    }
  };
  let len = file
    .metadata()
    .with_context(|| format!("inspect worker stderr log {}", path.display()))?
    .len();
  if len == 0 {
    return Ok(None);
  }
  let start = len.saturating_sub(TAIL_BYTES);
  file
    .seek(SeekFrom::Start(start))
    .with_context(|| format!("seek worker stderr log {}", path.display()))?;
  let mut bytes = Vec::new();
  file
    .take(TAIL_BYTES)
    .read_to_end(&mut bytes)
    .with_context(|| format!("read worker stderr log {}", path.display()))?;
  if start > 0 {
    if let Some(newline) = bytes.iter().position(|byte| *byte == b'\n') {
      bytes.drain(..=newline);
    }
  }
  let contents = String::from_utf8_lossy(&bytes).trim_end().to_string();
  if contents.is_empty() {
    return Ok(None);
  }
  Ok(Some(contents))
}

/// Attach the worker's captured stderr tail to a not-ready launch failure
/// so the error names the panic the supervisor only saw as silence (the
/// Codex `append_stderr_log_tail_context` + `PidLogTail::append_to_context`
/// shape). The base error's headline stays the message's first line; the
/// tail rides below it, one indented line per log line. An unreadable log
/// degrades to a note instead of replacing the launch failure, and a
/// silent worker (empty log) keeps its bare headline.
pub(crate) fn not_ready_with_tail(base: anyhow::Error, log_path: &Path) -> anyhow::Error {
  match read_tail(log_path) {
    Ok(Some(tail)) => anyhow!(
      "{base}\n\nsession worker stderr ({}):\n{}",
      log_path.display(),
      tail
        .lines()
        .map(|line| format!("  {line}"))
        .collect::<Vec<_>>()
        .join("\n")
    ),
    Ok(None) => base,
    Err(error) => anyhow!("{base}\n\nfailed to read session worker stderr log: {error:#}"),
  }
}

#[cfg(test)]
#[path = "worker_stderr_tests.rs"]
mod tests;
