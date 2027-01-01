use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, SystemTime};

use anyhow::{anyhow, Context as _, Result};
use eukhe_core::resources::settings::{
  resolve_session_dir, FileSettingsStorage, SettingsManager, SettingsStorage,
};
use sha2::{Digest, Sha256};

pub const AGENT_DIR_ENV: &str = "EUKHE_CODING_AGENT_DIR";
pub use eukhe_core::resources::settings::SESSION_DIR_ENV;
pub const CONFIG_DIR_NAME: &str = eukhe_platform::dirs::AGENT_DIR_NAME;

/// # Errors
pub fn home_dir() -> Result<PathBuf> {
  eukhe_platform::home_dir().ok_or_else(|| anyhow!("home directory not found: set HOME"))
}

/// # Errors
pub fn expand_tilde(path: &str) -> Result<PathBuf> {
  if let Some(rest) = path.strip_prefix("~/") {
    Ok(home_dir()?.join(rest))
  } else if path == "~" {
    home_dir()
  } else {
    Ok(PathBuf::from(path))
  }
}

/// # Errors
pub fn agent_dir() -> Result<PathBuf> {
  match std::env::var_os(AGENT_DIR_ENV) {
    Some(dir) if !dir.is_empty() => expand_tilde(&dir.to_string_lossy()),
    _ => Ok(home_dir()?.join(CONFIG_DIR_NAME)),
  }
}

#[derive(PartialEq, Eq)]
struct ConfigStamp {
  device: u64,
  inode: u64,
  modified: SystemTime,
  len: u64,
}

fn config_stamp(dir: &Path) -> std::io::Result<Option<ConfigStamp>> {
  use std::os::unix::fs::MetadataExt;
  let Some(metadata) = eukhe_platform::fs::missing(std::fs::metadata(dir.join("config.cfg")))?
  else {
    return Ok(None);
  };
  Ok(Some(ConfigStamp {
    device: metadata.dev(),
    inode: metadata.ino(),
    modified: metadata.modified()?,
    len: metadata.len(),
  }))
}

#[derive(PartialEq, Eq)]
struct SessionSettingsKey {
  agent_dir: PathBuf,
  global_config: Option<ConfigStamp>,
  project: Option<(PathBuf, Option<ConfigStamp>)>,
}

impl SessionSettingsKey {
  fn capture(storage: &FileSettingsStorage) -> Option<Self> {
    let agent_dir = storage.global_location()?.parent()?;
    let project = if storage.project_is_global() {
      None
    } else {
      let dir = storage.project_dir()?.join(CONFIG_DIR_NAME);
      let stamp = config_stamp(&dir).ok()?;
      Some((dir, stamp))
    };
    Some(Self {
      agent_dir: agent_dir.to_owned(),
      global_config: config_stamp(agent_dir).ok()?,
      project,
    })
  }
}

pub(crate) fn cached_settings(cwd: &Path, agent_dir: &Path) -> Arc<SettingsManager> {
  static CACHE: Mutex<Option<(SessionSettingsKey, Arc<SettingsManager>)>> = Mutex::new(None);
  let storage = FileSettingsStorage::new(cwd, agent_dir);
  let key = SessionSettingsKey::capture(&storage);
  let cached = CACHE
    .lock()
    .unwrap_or_else(PoisonError::into_inner)
    .as_ref()
    .filter(|(previous, _)| Some(previous) == key.as_ref())
    .map(|(_, settings)| Arc::clone(settings));
  if let Some(settings) = cached.filter(|settings| !settings.needs_reload_after_write()) {
    return settings;
  }
  let storage = Arc::new(storage);
  let settings = Arc::new(SettingsManager::from_storage(storage.clone()));
  if let Some(key) = key.filter(|key| SessionSettingsKey::capture(&storage).as_ref() == Some(key)) {
    *CACHE.lock().unwrap_or_else(PoisonError::into_inner) = Some((key, Arc::clone(&settings)));
  }
  settings
}

fn session_settings(agent_dir: &Path) -> Arc<SettingsManager> {
  cached_settings(agent_dir, agent_dir)
}

/// # Errors
pub fn sessions_dir(agent_dir: &Path) -> Result<PathBuf> {
  Ok(resolve_session_dir(None, &session_settings(agent_dir), agent_dir)?.path)
}

#[must_use]
pub fn logs_dir(agent_dir: &Path) -> PathBuf {
  agent_dir.join("logs")
}

/// # Errors
pub fn ensure_dir(path: &Path) -> Result<()> {
  eukhe_platform::perms::create_dir_all_private(path)
    .with_context(|| format!("create the private dir {}", path.display()))?;
  eukhe_platform::perms::restrict_dir(path)
    .with_context(|| format!("set mode 0700 on {}", path.display()))
}

#[must_use]
pub fn hash_key(input: &str, chars: usize) -> String {
  let digest = Sha256::digest(input.as_bytes());
  digest.iter().fold(String::new(), |mut key, b| {
    use std::fmt::Write;
    write!(key, "{b:02x}").expect("write to String");
    key
  })[..chars]
    .to_string()
}

#[must_use]
pub fn daemon_log_path(socket_path: &Path, agent_dir: &Path) -> PathBuf {
  let normalized = socket_path.to_string_lossy().to_string();
  let base = socket_path.file_name().map_or_else(
    || "daemon.sock".to_string(),
    |n| n.to_string_lossy().to_string(),
  );
  logs_dir(agent_dir).join(format!("{base}.{}.log", hash_key(&normalized, 8)))
}

pub struct RotatingLog {
  path: PathBuf,
  max_bytes: u64,
}

impl RotatingLog {
  #[must_use]
  pub fn new(path: PathBuf) -> Self {
    RotatingLog {
      path,
      max_bytes: 5 * 1024 * 1024,
    }
  }

  pub fn append(&self, line: &str) {
    if let Some(parent) = self.path.parent() {
      let _ = std::fs::create_dir_all(parent);
    }
    let Ok(mut file) = std::fs::OpenOptions::new()
      .create(true)
      .append(true)
      .open(&self.path)
    else {
      return;
    };
    let payload = format!("{line}\n");
    if let Ok(metadata) = file.metadata() {
      if metadata.len() + payload.len() as u64 > self.max_bytes {
        drop(file);
        let rotated = self.path.with_extension("log.1");
        let _ = std::fs::rename(&self.path, &rotated);
        if let Ok(reopened) = std::fs::OpenOptions::new()
          .create(true)
          .append(true)
          .open(&self.path)
        {
          file = reopened;
        } else {
          return;
        }
      }
    }
    let _ = file.write_all(payload.as_bytes());
  }
}

use std::io::Write as _;

#[must_use]
pub fn mtime_age(path: &Path) -> Option<Duration> {
  let modified = std::fs::metadata(path).and_then(|m| m.modified()).ok()?;
  SystemTime::now().duration_since(modified).ok()
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod session_settings_tests {
  use super::*;

  #[test]
  fn reuses_settings_until_the_document_is_created_replaced_or_deleted() -> Result<()> {
    let agent = tempfile::tempdir()?;
    let dir = agent.path();
    let document = dir.join("settings.json");
    assert_eq!(sessions_dir(dir)?, dir.join("sessions"));
    std::fs::write(&document, r#"{"sessionDir":"one"}"#)?;
    let first = session_settings(dir);
    assert_eq!(sessions_dir(dir)?, Path::new("one"));
    assert!(Arc::ptr_eq(&first, &session_settings(dir)));

    let replacement = dir.join("replacement");
    std::fs::write(&replacement, r#"{"sessionDir":"two"}"#)?;
    let modified = std::fs::metadata(&document)?.modified()?;
    filetime::set_file_mtime(&replacement, modified.into())?;
    std::fs::rename(replacement, &document)?;
    assert_eq!(sessions_dir(dir)?, Path::new("two"));
    std::fs::remove_file(document)?;
    assert_eq!(sessions_dir(dir)?, dir.join("sessions"));
    Ok(())
  }

  #[test]
  fn trusted_project_override_invalidates_a_global_cache_hit() -> Result<()> {
    let agent = tempfile::tempdir()?;
    let dir = agent.path();
    let global = serde_json::json!({"sessionDir": "global", "trustedProjects": [dir]});
    std::fs::write(dir.join("settings.json"), global.to_string())?;
    assert_eq!(sessions_dir(dir)?, Path::new("global"));
    let project = dir.join(CONFIG_DIR_NAME);
    std::fs::create_dir(&project)?;
    let document = project.join("settings.json");
    std::fs::write(&document, r#"{"sessionDir":"project"}"#)?;
    assert_eq!(sessions_dir(dir)?, Path::new("project"));
    std::fs::remove_file(document)?;
    assert_eq!(sessions_dir(dir)?, Path::new("global"));
    Ok(())
  }

  #[test]
  fn session_settings_follow_agent_and_config_overrides() -> Result<()> {
    let agent = tempfile::tempdir()?;
    let other = tempfile::tempdir()?;
    let config = agent.path().join("config.cfg");
    assert_eq!(sessions_dir(agent.path())?, agent.path().join("sessions"));
    std::fs::write(&config, "set sessionDir custom\n")?;
    assert_eq!(sessions_dir(agent.path())?, Path::new("custom"));
    assert_eq!(sessions_dir(other.path())?, other.path().join("sessions"));
    assert_eq!(sessions_dir(agent.path())?, Path::new("custom"));
    std::fs::remove_file(config)?;
    assert_eq!(sessions_dir(agent.path())?, agent.path().join("sessions"));
    Ok(())
  }
}
