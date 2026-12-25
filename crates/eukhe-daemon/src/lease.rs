use anyhow::{anyhow, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use eukhe_types::platform::process::ProcessIdentity;

pub const SESSION_LEASES_ENABLED_ENV: &str = "EUKHE_INTERNAL_SESSION_LEASES";
pub const SESSION_LEASE_OWNER_ID_ENV: &str = "EUKHE_INTERNAL_SESSION_LEASE_OWNER_ID";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct LeaseOwner {
  version: u32,
  token: String,
  #[serde(flatten)]
  process: ProcessIdentity,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  active_session_id: Option<String>,
  session_path: String,
  created_at: String,
}

#[derive(Debug, thiserror::Error)]
#[error("Session is already active in {owner}: {session_path}")]
pub struct SessionAlreadyActiveError {
  pub session_path: String,
  pub active_session_id: Option<String>,
  pub owner: String,
  pub holder_pid: Option<u32>,
}

impl SessionAlreadyActiveError {
  #[must_use]
  pub fn error_info(&self) -> eukhe_types::daemon::DaemonErrorInfo {
    eukhe_types::daemon::DaemonErrorInfo::SessionAlreadyActive {
      session_path: self.session_path.clone(),
      active_session_id: self.active_session_id.clone(),
    }
  }

  fn for_owner(session_path: &str, owner: Option<&LeaseOwner>) -> Self {
    SessionAlreadyActiveError {
      session_path: session_path.to_string(),
      active_session_id: owner
        .and_then(|o| o.active_session_id.clone())
        .filter(|id| !id.is_empty()),
      owner: owner
        .and_then(|o| o.active_session_id.clone())
        .filter(|id| !id.is_empty())
        .or_else(|| owner.map(|o| format!("another process (pid {})", o.process.pid)))
        .unwrap_or_else(|| "another process".to_string()),
      holder_pid: owner.map(|o| o.process.pid),
    }
  }
}

pub fn canonical_session_path(path: &Path) -> PathBuf {
  if let Ok(canonical) = path.canonicalize() {
    canonical
  } else if let Some(Ok(parent)) = path.parent().map(std::path::Path::canonicalize) {
    parent.join(path.file_name().unwrap_or_default())
  } else {
    path.to_path_buf()
  }
}

#[must_use]
pub fn get_process_start_id(pid: u32) -> Option<String> {
  eukhe_types::platform::process::process_start_id(pid)
}

/// # Errors
pub fn is_process_alive(pid: u32) -> anyhow::Result<bool> {
  eukhe_types::platform::process::is_process_alive(pid)
}

fn lease_directory(agent_dir: &Path, session_path: &Path) -> PathBuf {
  let canonical = canonical_session_path(session_path);
  let key = Sha256::digest(canonical.to_string_lossy().as_bytes())
    .iter()
    .fold(String::new(), |mut key, b| {
      use std::fmt::Write;
      write!(key, "{b:02x}").expect("write to String");
      key
    });
  agent_dir.join("session-leases").join(format!("{key}.lock"))
}

fn leases_enabled() -> bool {
  matches!(
    std::env::var(SESSION_LEASES_ENABLED_ENV).as_deref(),
    Ok("1" | "true" | "yes")
  )
}

fn read_owner(directory: &Path) -> Result<Option<LeaseOwner>> {
  let owner_path = directory.join("owner.json");
  let content = match fs::read_to_string(&owner_path) {
    Ok(content) => content,
    Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
    Err(error) => return Err(error.into()),
  };
  let owner: LeaseOwner = serde_json::from_str(&content).map_err(|e| {
    anyhow!(
      "Corrupt session lease owner file: {} - {e}",
      owner_path.display()
    )
  })?;
  Ok(Some(owner))
}

fn ensure_reclaimable(directory: &Path, canonical: &Path) -> Result<()> {
  let existing = read_owner(directory)?;
  if !lease_reclaimable(directory, existing.as_ref()) {
    return Err(
      SessionAlreadyActiveError::for_owner(&canonical.to_string_lossy(), existing.as_ref()).into(),
    );
  }
  Ok(())
}

const OWNER_REFRESH: Duration = Duration::from_secs(60);

const UNVERIFIED_OWNER_STALE_AFTER: Duration = Duration::from_secs(5 * OWNER_REFRESH.as_secs());

fn lease_reclaimable(directory: &Path, owner: Option<&LeaseOwner>) -> bool {
  let Some(owner) = owner else {
    return true;
  };
  if !owner.process.is_alive() {
    return true;
  }
  let verified =
    owner.process.process_start_id.is_some() && get_process_start_id(owner.process.pid).is_some();
  !verified
    && crate::paths::mtime_age(&directory.join("owner.json"))
      .is_some_and(|age| age > UNVERIFIED_OWNER_STALE_AFTER)
}

fn is_rename_target_contention(error: &std::io::Error) -> bool {
  matches!(
    error.kind(),
    std::io::ErrorKind::AlreadyExists | std::io::ErrorKind::DirectoryNotEmpty
  )
}

fn reclaim_stale(directory: &Path) -> bool {
  let stale = directory.with_extension(format!(
    "lock.stale-{}-{}",
    std::process::id(),
    uuid::Uuid::new_v4().simple()
  ));
  match fs::rename(directory, &stale) {
    Ok(()) => {
      let _ = fs::remove_dir_all(&stale);
      true
    }
    Err(error) => error.kind() == std::io::ErrorKind::NotFound,
  }
}

const STALE_GUARD_AFTER: Duration = Duration::from_secs(5);

const FAST_GUARD_ATTEMPTS: u32 = 100;

const THROUGH_STALE_SLACK: Duration = Duration::from_millis(500);

#[derive(Clone, Copy)]
enum GuardWait {
  Fast,
  ThroughStale,
}

fn with_lease_guard<T>(
  directory: &Path,
  wait: GuardWait,
  action: impl FnOnce() -> Result<T>,
) -> Result<T> {
  let guard = PathBuf::from(format!("{}.guard", directory.display()));
  let deadline = match wait {
    GuardWait::Fast => None,
    GuardWait::ThroughStale => {
      Some(std::time::Instant::now() + STALE_GUARD_AFTER + THROUGH_STALE_SLACK)
    }
  };
  let mut acquired = false;
  let mut attempt = 0u32;
  loop {
    match fs::create_dir(&guard) {
      Ok(()) => {
        acquired = true;
        break;
      }
      Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
        attempt += 1;
        let exhausted = if let Some(deadline) = deadline {
          std::time::Instant::now() >= deadline
        } else {
          attempt >= FAST_GUARD_ATTEMPTS
        };
        if exhausted {
          break;
        }
        if crate::paths::mtime_age(&guard).is_some_and(|age| age > STALE_GUARD_AFTER)
          && if let Ok(owner) = read_owner(directory) {
            lease_reclaimable(directory, owner.as_ref())
          } else {
            false
          }
          && fs::remove_dir_all(&guard).is_ok()
        {
          continue;
        }
        std::thread::sleep(Duration::from_millis(10 + u64::from(attempt % 5)));
      }
      Err(error) => return Err(error.into()),
    }
  }
  if !acquired {
    return Err(anyhow!(
      "Could not coordinate session lease: {}",
      directory.display()
    ));
  }
  let result = action();
  let _ = fs::remove_dir_all(&guard);
  result
}

#[derive(Debug)]
pub struct SessionLease {
  pub session_path: PathBuf,
  opened_path: PathBuf,
  directory: PathBuf,
  token: String,
  released: std::sync::atomic::AtomicBool,
  refresh_stop: std::sync::Mutex<Option<std::sync::mpsc::Sender<()>>>,
}

impl SessionLease {
  pub fn release(&self) {
    if self
      .released
      .swap(true, std::sync::atomic::Ordering::SeqCst)
    {
      return;
    }
    if let Ok(mut refresh_stop) = self.refresh_stop.lock() {
      refresh_stop.take();
    }
    let _ = eukhe_core::session::window::flush_cache(&self.opened_path);
    crate::session_store::persist_info_sidecar(&self.opened_path);
    let _ = with_lease_guard(&self.directory, GuardWait::Fast, || {
      if let Ok(Some(owner)) = read_owner(&self.directory) {
        if owner.token == self.token {
          reclaim_stale(&self.directory);
        }
      }
      Ok(())
    });
  }
}

impl Drop for SessionLease {
  fn drop(&mut self) {
    self.release();
  }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LiveLeaseOwner {
  pub pid: u32,
  pub active_session_id: Option<String>,
}

#[must_use]
pub fn live_lease_owner(agent_dir: &Path, session_path: &Path) -> Option<LiveLeaseOwner> {
  let directory = lease_directory(agent_dir, session_path);
  let owner = read_owner(&directory).ok()??;
  if lease_reclaimable(&directory, Some(&owner)) {
    return None;
  }
  Some(LiveLeaseOwner {
    pid: owner.process.pid,
    active_session_id: owner.active_session_id.filter(|id| !id.is_empty()),
  })
}

/// # Errors
pub fn acquire_session_lease(
  session_path: Option<&Path>,
  agent_dir: &Path,
) -> Result<Option<SessionLease>> {
  let Some(session_path) = session_path.filter(|p| !p.as_os_str().is_empty()) else {
    return Ok(None);
  };
  if !leases_enabled() {
    return Ok(None);
  }
  acquire_runtime_session_lease(session_path, agent_dir).map(Some)
}

/// # Errors
pub fn acquire_runtime_session_lease(
  session_path: &Path,
  agent_dir: &Path,
) -> Result<SessionLease> {
  let canonical = canonical_session_path(session_path);
  let root = agent_dir.join("session-leases");
  eukhe_core::platform::perms::create_dir_all_private(&root)?;
  let directory = lease_directory(agent_dir, &canonical);

  with_lease_guard(&directory, GuardWait::ThroughStale, || {
    for _ in 0..3 {
      let token = uuid::Uuid::new_v4().to_string();
      let candidate = directory.with_extension(format!(
        "lock.candidate-{}-{}",
        std::process::id(),
        uuid::Uuid::new_v4().simple()
      ));
      eukhe_core::platform::perms::create_dir_all_private(&candidate)?;
      let owner = LeaseOwner {
        version: 1,
        token: token.clone(),
        process: ProcessIdentity::current(),
        active_session_id: std::env::var(SESSION_LEASE_OWNER_ID_ENV).ok(),
        session_path: canonical.to_string_lossy().to_string(),
        created_at: crate::util::now_iso(),
      };
      let owner_path = candidate.join("owner.json");
      {
        use std::io::Write as _;
        let mut options = fs::OpenOptions::new();
        options.write(true).create(true).truncate(true);
        eukhe_core::platform::perms::set_private_mode(&mut options);
        options
          .open(&owner_path)?
          .write_all((serde_json::to_string_pretty(&owner)? + "\n").as_bytes())?;
      }
      let (refresh_stop, stopped) = std::sync::mpsc::channel::<()>();
      let refresh_directory = directory.clone();
      let refresh_token = token.clone();
      let spawned = std::thread::Builder::new()
        .name("session-lease-refresh".to_string())
        .spawn(move || {
          while let Err(std::sync::mpsc::RecvTimeoutError::Timeout) =
            stopped.recv_timeout(OWNER_REFRESH)
          {
            let ours = read_owner(&refresh_directory)
              .ok()
              .flatten()
              .is_some_and(|owner| owner.token == refresh_token);
            if !ours {
              return;
            }
            let owner_path = refresh_directory.join("owner.json");
            if let Err(error) = fs::File::options()
              .write(true)
              .open(&owner_path)
              .and_then(|file| file.set_modified(std::time::SystemTime::now()))
            {
              eprintln!(
                "session lease refresh of {} failed: {error}",
                owner_path.display()
              );
            }
          }
        });
      if let Err(error) = spawned {
        let _ = fs::remove_dir_all(&candidate);
        return Err(error.into());
      }
      match fs::rename(&candidate, &directory) {
        Ok(()) => {
          return Ok(SessionLease {
            session_path: canonical.clone(),
            opened_path: session_path.to_path_buf(),
            directory: directory.clone(),
            token,
            released: std::sync::atomic::AtomicBool::new(false),
            refresh_stop: std::sync::Mutex::new(Some(refresh_stop)),
          });
        }
        Err(error) => {
          let _ = fs::remove_dir_all(&candidate);
          if error.kind() == std::io::ErrorKind::NotFound {
            continue;
          }
          if is_rename_target_contention(&error) {
            ensure_reclaimable(&directory, &canonical)?;
            reclaim_stale(&directory);
            continue;
          }
          return Err(error.into());
        }
      }
    }
    ensure_reclaimable(&directory, &canonical)?;
    Err(anyhow!(
      "Could not acquire session lease: {}",
      canonical.display()
    ))
  })
}

pub(crate) fn reclaim_dead_owner_leases(agent_dir: &Path) -> usize {
  let root = agent_dir.join("session-leases");
  let Ok(entries) = fs::read_dir(&root) else {
    return 0;
  };
  let mut removed = 0;
  for entry in entries.flatten() {
    let path = entry.path();
    if !entry.file_type().is_ok_and(|file_type| file_type.is_dir()) {
      continue;
    }
    let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
      continue;
    };
    if std::path::Path::new(name)
      .extension()
      .is_some_and(|extension| extension.eq_ignore_ascii_case("lock"))
    {
      let reclaimed = with_lease_guard(&path, GuardWait::Fast, || {
        let existing = read_owner(&path)?;
        Ok(lease_reclaimable(&path, existing.as_ref()) && reclaim_stale(&path))
      });
      if reclaimed.unwrap_or(false) {
        removed += 1;
      }
    } else if name.contains(".lock.stale-") && fs::remove_dir_all(&path).is_ok() {
      removed += 1;
    }
  }
  removed
}

#[cfg(test)]
#[path = "lease_tests.rs"]
mod tests;
