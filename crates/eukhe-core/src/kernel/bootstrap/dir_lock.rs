use std::io::Write;
use std::path::{Path, PathBuf};

use eukhe_bend::wire::{Writer, NAT_MAX};
use eukhe_bend::{Entry, Error};

const BOOTSTRAP_LOCK_NAME: &str = ".bootstrap.lock";
const BOOTSTRAP_LOCK_RETRY_MS: u64 = 100;

const CANDIDATE_INFIX: &str = ".candidate-";
const STALE_INFIX: &str = ".stale-";

fn is_process_alive(pid: u32) -> bool {
  crate::platform::process::pid_exists(pid)
}

pub(crate) enum DirLockAttempt {
  Acquired,
  Held,
  Reclaimed,
}

fn strict_pid(raw: Option<&str>) -> Option<u32> {
  let trimmed = raw?.trim();
  if trimmed.is_empty() || !trimmed.chars().all(|c| c.is_ascii_digit()) {
    return None;
  }
  let parsed: u32 = trimmed.parse().ok()?;
  (parsed > 0).then_some(parsed)
}

fn remove_quietly(path: &Path, message: &str) {
  match std::fs::remove_file(path) {
    Ok(()) => {}
    Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
    Err(error) => {
      tracing::warn!(%error, path = %path.display(), "{message}");
    }
  }
}

struct Candidate(PathBuf);

impl Drop for Candidate {
  fn drop(&mut self) {
    remove_quietly(&self.0, "kernel lock candidate not removed");
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Leftover {
  Candidate(bool),
  Aside(bool),
  Other,
}

fn leftover(lock_name: &str, file_name: &str) -> Leftover {
  let Some(rest) = file_name.strip_prefix(lock_name) else {
    return Leftover::Other;
  };
  let Some((token, aside)) = rest
    .strip_prefix(CANDIDATE_INFIX)
    .map(|token| (token, false))
    .or_else(|| rest.strip_prefix(STALE_INFIX).map(|token| (token, true)))
  else {
    return Leftover::Other;
  };
  match strict_pid(token.split_once('-').map(|(pid, _)| pid)) {
    Some(owner) if aside => Leftover::Aside(is_process_alive(owner)),
    Some(owner) => Leftover::Candidate(is_process_alive(owner)),
    None => Leftover::Other,
  }
}

fn keeps(files: &[Leftover]) -> Result<Vec<bool>, Error> {
  let mut request = Writer::new();
  request.tag(1).count(files.len());
  for file in files {
    match *file {
      Leftover::Candidate(alive) => request.tag(0).bool(alive),
      Leftover::Aside(alive) => request.tag(1).bool(alive),
      Leftover::Other => request.tag(2).bool(true),
    };
  }
  Entry::KernelLocal.query(&mut request, |reader| {
    let count = reader.count()?;
    (0..count)
      .map(|_| reader.bool())
      .collect::<Result<Vec<bool>, _>>()
  })
}

pub(crate) fn sweep_leftovers(lock_path: &Path) {
  let (Some(dir), Some(lock_name)) = (
    lock_path.parent(),
    lock_path.file_name().and_then(|name| name.to_str()),
  ) else {
    return;
  };
  let entries = match std::fs::read_dir(dir) {
    Ok(entries) => entries,
    Err(error) => {
      tracing::warn!(%error, dir = %dir.display(), "kernel lock leftovers not swept");
      return;
    }
  };
  let (paths, files): (Vec<PathBuf>, Vec<Leftover>) = entries
    .flatten()
    .map(|entry| {
      let file = entry
        .file_name()
        .to_str()
        .map_or(Leftover::Other, |name| leftover(lock_name, name));
      (entry.path(), file)
    })
    .unzip();
  let kept = eukhe_bend::expect_core(Entry::KernelLocal, keeps(&files));
  for (path, _) in paths.iter().zip(kept).filter(|(_, keep)| !*keep) {
    remove_quietly(path, "kernel lock leftover not removed");
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Seen {
  Linked,
  Vanished,
  Owner(bool),
  NoOwner(Option<u64>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Verdict {
  Got,
  Busy,
  Free,
}

fn verdict(seen: Seen) -> Result<Verdict, Error> {
  let mut request = Writer::new();
  request.tag(2);
  match seen {
    Seen::Linked => request.tag(0),
    Seen::Vanished => request.tag(1),
    Seen::Owner(alive) => request.tag(2).bool(alive),
    Seen::NoOwner(None) => request.tag(3).none(),
    Seen::NoOwner(Some(age_ms)) => request.tag(3).some().nat(age_ms.min(NAT_MAX)),
  };
  Entry::KernelLocal.query(&mut request, |reader| {
    Ok(match reader.tag_of(3, "a lock attempt's end")? {
      0 => Verdict::Got,
      1 => Verdict::Busy,
      _ => Verdict::Free,
    })
  })
}

fn lock_age_ms(lock_path: &Path) -> Option<u64> {
  let modified = std::fs::metadata(lock_path).ok()?.modified().ok()?;
  let age = std::time::SystemTime::now().duration_since(modified).ok()?;
  Some(u64::try_from(age.as_millis()).unwrap_or(u64::MAX))
}

fn seen_at(lock_path: &Path) -> Seen {
  let owner = match std::fs::read_to_string(lock_path) {
    Ok(raw) => strict_pid(Some(&raw)),
    Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Seen::Vanished,
    Err(error) if error.kind() == std::io::ErrorKind::IsADirectory => strict_pid(
      std::fs::read_to_string(lock_path.join("pid"))
        .ok()
        .as_deref(),
    ),
    Err(_) => None,
  };
  owner.map_or_else(
    || Seen::NoOwner(lock_age_ms(lock_path)),
    |pid| Seen::Owner(is_process_alive(pid)),
  )
}

pub(crate) fn try_acquire_dir_lock(lock_path: &Path) -> anyhow::Result<DirLockAttempt> {
  std::fs::create_dir_all(lock_path.parent().unwrap_or_else(|| Path::new("/")))?;
  let token = format!("{}-{}", std::process::id(), uuid::Uuid::new_v4());
  let stem = lock_path.file_name().unwrap_or_default().to_string_lossy();
  let candidate = Candidate(lock_path.with_file_name(format!("{stem}{CANDIDATE_INFIX}{token}")));
  {
    let mut options = std::fs::OpenOptions::new();
    options.create(true).write(true).truncate(true);
    crate::platform::perms::set_private_mode(&mut options);
    let mut file = options.open(&candidate.0)?;
    writeln!(file, "{}", std::process::id())?;
  }
  let seen = if std::fs::hard_link(&candidate.0, lock_path).is_ok() {
    Seen::Linked
  } else {
    seen_at(lock_path)
  };
  Ok(match verdict(seen)? {
    Verdict::Got => DirLockAttempt::Acquired,
    Verdict::Busy => DirLockAttempt::Held,
    Verdict::Free => {
      let aside_path = lock_path.with_file_name(format!("{stem}{STALE_INFIX}{token}"));
      match std::fs::rename(lock_path, &aside_path) {
        Ok(()) => {
          if std::fs::remove_file(&aside_path).is_ok() {
            DirLockAttempt::Reclaimed
          } else {
            DirLockAttempt::Held
          }
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => DirLockAttempt::Reclaimed,
        Err(_) => DirLockAttempt::Held,
      }
    }
  })
}

pub(crate) async fn acquire_bootstrap_lock(venv: &Path) -> anyhow::Result<impl Drop> {
  let lock_dir = venv.with_file_name(format!(
    "{}{}",
    venv.file_name().unwrap_or_default().to_string_lossy(),
    BOOTSTRAP_LOCK_NAME
  ));
  std::fs::create_dir_all(lock_dir.parent().unwrap_or_else(|| Path::new("/")))?;
  sweep_leftovers(&lock_dir);
  loop {
    match try_acquire_dir_lock(&lock_dir)? {
      DirLockAttempt::Acquired => {
        struct Guard(PathBuf);
        impl Drop for Guard {
          fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
          }
        }
        return Ok(Guard(lock_dir));
      }
      DirLockAttempt::Held | DirLockAttempt::Reclaimed => {
        tokio::time::sleep(std::time::Duration::from_millis(BOOTSTRAP_LOCK_RETRY_MS)).await;
      }
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn the_lock_verdicts_come_from_the_compiled_core() {
    let files = [
      Leftover::Candidate(false),
      Leftover::Candidate(true),
      Leftover::Aside(false),
      Leftover::Other,
    ];
    assert_eq!(
      (
        keeps(&files).expect("the sweep"),
        verdict(Seen::NoOwner(Some(30_001))).expect("an old lock"),
        verdict(Seen::NoOwner(Some(30_000))).expect("a young lock"),
      ),
      (vec![false, true, false, true], Verdict::Free, Verdict::Busy)
    );
  }
}
