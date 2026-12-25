use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard, OnceLock};

use anyhow::Result;
use eukhe_bend::rules::config;

use super::flight::RefreshFlights;
use super::types::AuthStorageData;

pub const AUTH_FILE_NAME: &str = "auth.json";

pub trait AuthStorageBackend: Send + Sync {
  /// # Errors
  fn read(&self) -> Result<Option<String>> {
    let mut content = None;
    self.with_lock(&mut |current| {
      content = current;
      Ok(((), None))
    })?;
    Ok(content)
  }

  /// # Errors
  fn with_lock(
    &self,
    update: &mut dyn FnMut(Option<String>) -> Result<((), Option<String>)>,
  ) -> Result<()>;

  fn flights(&self) -> Arc<RefreshFlights>;

  fn location(&self) -> String;
}

use crate::platform::lock_dir::LockDir as LockGuard;

const STALE_AFTER: std::time::Duration = std::time::Duration::from_secs(10);

const REFRESH_STALE_AFTER: std::time::Duration = std::time::Duration::from_secs(20);

const REFRESH_LOCK_ATTEMPTS: u32 = 500;
const REFRESH_LOCK_INTERVAL: std::time::Duration = std::time::Duration::from_millis(50);

pub struct FileAuthStorageBackend {
  auth_path: PathBuf,
}

impl FileAuthStorageBackend {
  pub fn new(auth_path: impl Into<PathBuf>) -> Self {
    FileAuthStorageBackend {
      auth_path: auth_path.into(),
    }
  }

  fn ensure_parent_dir(&self) -> Result<()> {
    if let Some(dir) = self.auth_path.parent() {
      crate::platform::perms::create_dir_all_private(dir)?;
    }
    Ok(())
  }

  fn ensure_file_exists(&self) -> Result<()> {
    let mut options = fs::OpenOptions::new();
    options.create_new(true).write(true);
    crate::platform::perms::set_private_mode(&mut options);
    let opened = options.open(&self.auth_path).map(|mut file| {
      // The TS initializer writes exactly "{}".
      use std::io::Write;
      let _ = file.write_all(b"{}");
    });
    if let Err(error) = opened {
      if error.kind() != std::io::ErrorKind::AlreadyExists {
        return Err(error.into());
      }
    }
    Ok(())
  }

  fn document(&self) -> Result<PathBuf> {
    if let Ok(real) = fs::canonicalize(&self.auth_path) {
      return Ok(real);
    }
    self.ensure_parent_dir()?;
    self.ensure_file_exists()?;
    super::super::settings::storage::realpath_if_present(&self.auth_path)
  }

  fn acquire_lock(real: &Path) -> std::io::Result<LockGuard> {
    LockGuard::acquire_retrying(real, STALE_AFTER, 10, std::time::Duration::from_millis(20))
  }

  /// # Errors
  pub(crate) fn refresh_lock(&self) -> Result<LockGuard> {
    let mut lock = self.document()?.into_os_string();
    lock.push(".refresh");
    LockGuard::acquire_retrying(
      Path::new(&lock),
      REFRESH_STALE_AFTER,
      REFRESH_LOCK_ATTEMPTS,
      REFRESH_LOCK_INTERVAL,
    )
    .map_err(lock_failure)
  }

  fn read_current(&self) -> Result<Option<String>> {
    crate::platform::fs::missing(fs::read_to_string(&self.auth_path)).map_err(|error| {
      anyhow::Error::new(error).context(format!("Failed to read {}", self.auth_path.display()))
    })
  }
}

fn lock_failure(error: std::io::Error) -> anyhow::Error {
  if error.kind() == std::io::ErrorKind::WouldBlock {
    anyhow::anyhow!("Failed to acquire auth storage lock: {error}")
  } else {
    error.into()
  }
}

fn process_lock(path: &Path) -> MutexGuard<'static, ()> {
  static LOCKS: OnceLock<Mutex<HashMap<PathBuf, &'static Mutex<()>>>> = OnceLock::new();
  let registry = LOCKS.get_or_init(|| Mutex::new(HashMap::new()));
  let lock = {
    let mut registry = registry.lock().expect("auth process-lock registry");
    *registry
      .entry(path.to_path_buf())
      .or_insert_with(|| Box::leak(Box::new(Mutex::new(()))))
  };
  lock
    .lock()
    .unwrap_or_else(std::sync::PoisonError::into_inner)
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct FileIdentity {
  dev: u64,
  ino: u64,
  mtime_sec: i64,
  mtime_nsec: i64,
  len: u64,
}

fn stat_identity(metadata: &fs::Metadata) -> FileIdentity {
  use std::os::unix::fs::MetadataExt;
  FileIdentity {
    dev: metadata.dev(),
    ino: metadata.ino(),
    mtime_sec: metadata.mtime(),
    mtime_nsec: metadata.mtime_nsec(),
    len: metadata.len(),
  }
}

struct CachedRead {
  identity: FileIdentity,
  content: String,
}

static READ_CACHE: OnceLock<Mutex<HashMap<PathBuf, CachedRead>>> = OnceLock::new();

fn read_cache() -> &'static Mutex<HashMap<PathBuf, CachedRead>> {
  READ_CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

impl AuthStorageBackend for FileAuthStorageBackend {
  fn read(&self) -> Result<Option<String>> {
    let real = self.document()?;
    let _process_guard = process_lock(&real);
    let now_identity = fs::metadata(&real)
      .ok()
      .map(|metadata| stat_identity(&metadata));
    if let Some(content) = now_identity.and_then(|identity| {
      read_cache()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .get(&real)
        .filter(|entry| entry.identity == identity)
        .map(|entry| entry.content.clone())
    }) {
      return Ok(Some(content));
    }
    let content = match Self::acquire_lock(&real) {
      Ok(guard) => {
        let content = self.read_current()?;
        drop(guard);
        content
      }
      Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
        let content = self.read_current()?;
        let whole = content
          .as_deref()
          .is_some_and(|text| !text.is_empty() && parse_storage_data(Some(text)).is_ok());
        if !whole {
          return Err(lock_failure(error));
        }
        content
      }
      Err(error) => return Err(lock_failure(error)),
    };
    if let (Some(identity), Some(content)) = (now_identity, content.as_deref()) {
      read_cache()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .insert(
          real,
          CachedRead {
            identity,
            content: content.to_string(),
          },
        );
    }
    Ok(content)
  }

  fn with_lock(
    &self,
    update: &mut dyn FnMut(Option<String>) -> Result<((), Option<String>)>,
  ) -> Result<()> {
    let real = self.document()?;
    let _process_guard = process_lock(&real);
    let guard = Self::acquire_lock(&real).map_err(lock_failure)?;
    let current = self.read_current()?;
    let ((), next) = update(current)?;
    if let Some(next) = next {
      super::super::settings::storage::atomic_write_with(
        &real,
        &next,
        super::super::settings::storage::AtomicWriteOptions { fsync: true },
      )?;
    }
    drop(guard);
    Ok(())
  }

  fn location(&self) -> String {
    self.auth_path.display().to_string()
  }

  fn flights(&self) -> Arc<RefreshFlights> {
    static FLIGHTS: LazyLock<Mutex<HashMap<PathBuf, Arc<RefreshFlights>>>> =
      LazyLock::new(|| Mutex::new(HashMap::new()));
    let key = super::super::settings::storage::realpath_if_present(&self.auth_path)
      .unwrap_or_else(|_| self.auth_path.clone());
    Arc::clone(
      FLIGHTS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .entry(key)
        .or_default(),
    )
  }
}

#[derive(Default)]
pub struct InMemoryAuthStorageBackend {
  value: Mutex<Option<String>>,
  flights: Arc<RefreshFlights>,
}

impl AuthStorageBackend for InMemoryAuthStorageBackend {
  fn with_lock(
    &self,
    update: &mut dyn FnMut(Option<String>) -> Result<((), Option<String>)>,
  ) -> Result<()> {
    let mut guard = self.value.lock().unwrap();
    let ((), next) = update(guard.clone())?;
    if let Some(next) = next {
      *guard = Some(next);
    }
    Ok(())
  }

  fn location(&self) -> String {
    "in-memory auth storage".to_owned()
  }

  fn flights(&self) -> Arc<RefreshFlights> {
    Arc::clone(&self.flights)
  }
}

/// # Errors
pub fn parse_storage_data(content: Option<&str>) -> Result<AuthStorageData> {
  let content = content.filter(|content| !content.is_empty());
  let Some(content) = content else {
    return Ok(AuthStorageData::default());
  };
  let value: serde_json::Value = serde_json::from_str(content)?;
  let serde_json::Value::Object(map) = value else {
    anyhow::bail!("Invalid auth storage: expected a JSON object");
  };
  Ok(AuthStorageData(map))
}

/// # Errors
pub fn edit_storage_data(
  content: Option<&str>,
  decide: impl FnOnce(&AuthStorageData) -> Option<config::Edit<String, serde_json::Value>>,
) -> Result<Option<AuthStorageData>> {
  let (data, read, broken) = match content
    .filter(|content| !content.is_empty())
    .map(|content| parse_storage_data(Some(content)))
  {
    None => (AuthStorageData::default(), config::Read::Missing, None),
    Some(Ok(data)) => {
      let read = config::Read::Parsed(
        data
          .0
          .iter()
          .map(|(key, value)| (key.clone(), value.clone()))
          .collect(),
      );
      (data, read, None)
    }
    Some(Err(error)) => (
      AuthStorageData::default(),
      config::Read::Broken,
      Some(error),
    ),
  };
  let Some(edit) = decide(&data) else {
    return if let Some(error) = broken {
      Err(error)
    } else {
      Ok(None)
    };
  };
  let written = config::rmw(read, edit).ok_or_else(|| {
    broken.unwrap_or_else(|| anyhow::anyhow!("the compiled core refused a readable auth document"))
  })?;
  Ok(Some(AuthStorageData(written.into_iter().collect())))
}

#[cfg(test)]
#[path = "storage_tests.rs"]
mod tests;
