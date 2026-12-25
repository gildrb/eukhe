use std::fs::File;
use std::io::{Read as _, Seek as _, SeekFrom};
use std::path::{Path, PathBuf};

use anyhow::{anyhow, Context, Result};

const TAIL_BYTES: u64 = 4096;

const RETAINED_FILES: usize = 64;

const PRUNE_PROTECTION_SECS: u64 = 120;

pub(crate) fn log_path(agent_dir: &Path, worker_id: &str) -> PathBuf {
  crate::paths::logs_dir(agent_dir).join(format!("worker-{worker_id}.stderr.log"))
}

/// # Errors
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

fn socket_log_name(name: &str) -> bool {
  let stem = name
    .strip_suffix(".log.1")
    .or_else(|| name.strip_suffix(".log"))
    .unwrap_or("");
  stem
    .rsplit_once('.')
    .is_some_and(|(_, hash)| hash.len() == 8 && hash.bytes().all(|b| b.is_ascii_hexdigit()))
}

pub(crate) fn prune_socket_logs(agent_dir: &Path, socket_path: &Path) -> usize {
  let keep = crate::paths::daemon_log_path(socket_path, agent_dir);
  prune_retained(&crate::paths::logs_dir(agent_dir), &keep, socket_log_name)
}

/// # Errors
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
