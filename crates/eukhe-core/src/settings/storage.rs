use std::collections::HashMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, OnceLock};

use anyhow::{anyhow, Result};

pub const CONFIG_DIR_NAME: &str = ".eukhe";

pub const PROFILE_DIR: &str = "agents";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SettingsScope {
  Global,
  Project,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Holding {
  Plain,
  Link,
}

pub trait SettingsStorage: Send + Sync {
  /// # Errors
  fn read(&self, scope: SettingsScope) -> Result<Option<String>> {
    let mut content = None;
    self.with_lock(scope, &mut |current| {
      content = current;
      None
    })?;
    Ok(content)
  }

  /// # Errors
  fn with_lock(
    &self,
    scope: SettingsScope,
    update: &mut dyn FnMut(Option<String>) -> Option<String>,
  ) -> Result<()>;

  fn project_dir(&self) -> Option<&Path>;

  fn global_location(&self) -> Option<&Path>;

  fn project_is_global(&self) -> bool;

  fn holding(&self, scope: SettingsScope) -> Holding;

  /// # Errors
  fn read_cfg(&self, scope: SettingsScope, name: &str) -> Result<Option<String>>;

  /// # Errors
  fn with_cfg_lock(
    &self,
    scope: SettingsScope,
    name: &str,
    update: &mut dyn FnMut(Option<String>) -> Option<String>,
  ) -> Result<()>;
}

pub struct FileSettingsStorage {
  global_path: PathBuf,
  project_dir: PathBuf,
  project_path: PathBuf,
  project_is_global: bool,
}

fn plain_cfg_name(name: &str) -> Result<&str> {
  let plain = !name.is_empty()
    && Path::new(name)
      .components()
      .all(|component| matches!(component, std::path::Component::Normal(_)));
  plain
    .then_some(name)
    .ok_or_else(|| anyhow!("`{name}` is not a cfg file name"))
}

use crate::platform::lock_dir::LockDir as LockGuard;

const STALE_AFTER: std::time::Duration = std::time::Duration::from_secs(10);

impl FileSettingsStorage {
  pub fn new(cwd: impl Into<PathBuf>, agent_dir: impl Into<PathBuf>) -> Self {
    let agent_dir: PathBuf = agent_dir.into();
    let project_dir: PathBuf = cwd.into();
    let project_config_dir = project_dir.join(CONFIG_DIR_NAME);
    FileSettingsStorage {
      global_path: agent_dir.join("settings.json"),
      project_path: project_config_dir.join("settings.json"),
      project_is_global: same_dir(&project_config_dir, &agent_dir),
      project_dir,
    }
  }

  fn path(&self, scope: SettingsScope) -> &Path {
    match scope {
      SettingsScope::Global => &self.global_path,
      SettingsScope::Project => &self.project_path,
    }
  }

  fn cfg_path(&self, scope: SettingsScope, name: &str) -> Result<PathBuf> {
    Ok(self.path(scope).with_file_name(plain_cfg_name(name)?))
  }

  fn acquire_lock(path: &Path) -> Result<LockGuard> {
    let max_attempts = 10;
    let mut last_error: Option<std::io::Error> = None;
    for _ in 1..=max_attempts {
      match LockGuard::acquire(path, STALE_AFTER) {
        Ok(guard) => return Ok(guard),
        Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
          last_error = last_error.or(Some(error));
        }
        Err(error) => return Err(error.into()),
      }
      std::thread::sleep(std::time::Duration::from_millis(20));
    }
    Err(anyhow!(
      "Failed to acquire settings lock: {}",
      last_error.map_or_else(|| "busy".into(), |e| e.to_string())
    ))
  }
}

fn same_dir(left: &Path, right: &Path) -> bool {
  match (fs::canonicalize(left), fs::canonicalize(right)) {
    (Ok(left), Ok(right)) => left == right,
    _ => left == right,
  }
}

fn process_lock(path: &Path) -> MutexGuard<'static, ()> {
  static LOCKS: OnceLock<Mutex<HashMap<PathBuf, &'static Mutex<()>>>> = OnceLock::new();
  let registry = LOCKS.get_or_init(|| Mutex::new(HashMap::new()));
  let lock = {
    let mut registry = registry.lock().expect("settings process-lock registry");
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

impl SettingsStorage for FileSettingsStorage {
  fn read(&self, scope: SettingsScope) -> Result<Option<String>> {
    let path = self.path(scope);
    let _process_guard = process_lock(path);
    let now_identity = fs::metadata(path)
      .ok()
      .map(|metadata| stat_identity(&metadata));
    let Some(identity) = now_identity else {
      return Ok(None);
    };
    {
      let cache = read_cache()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
      if let Some(entry) = cache.get(path).filter(|entry| entry.identity == identity) {
        return Ok(Some(entry.content.clone()));
      }
    }
    let guard = Self::acquire_lock(path)?;
    let content = fs::read_to_string(path)?;
    drop(guard);
    read_cache()
      .lock()
      .unwrap_or_else(std::sync::PoisonError::into_inner)
      .insert(
        path.to_path_buf(),
        CachedRead {
          identity,
          content: content.clone(),
        },
      );
    Ok(Some(content))
  }

  fn with_lock(
    &self,
    scope: SettingsScope,
    update: &mut dyn FnMut(Option<String>) -> Option<String>,
  ) -> Result<()> {
    let path = self.path(scope);
    let _process_guard = process_lock(path);
    let file_exists = path.exists();
    let mut held = file_exists.then(|| Self::acquire_lock(path)).transpose()?;
    let current = file_exists.then(|| fs::read_to_string(path)).transpose()?;
    let mut next = update(current);
    if next.is_some() {
      if let Some(dir) = path.parent().filter(|dir| !dir.exists()) {
        fs::create_dir_all(dir)?;
      }
      if held.is_none() {
        held = Some(Self::acquire_lock(path)?);
        if path.exists() {
          next = update(Some(fs::read_to_string(path)?));
        }
      }
      if let Some(content) = next {
        atomic_write_with(path, &content, AtomicWriteOptions { fsync: true })?;
      }
    }
    drop(held);
    Ok(())
  }

  fn read_cfg(&self, scope: SettingsScope, name: &str) -> Result<Option<String>> {
    let path = self.cfg_path(scope, name)?;
    let _process_guard = process_lock(&path);
    read_cfg_file(&path)
  }

  fn with_cfg_lock(
    &self,
    scope: SettingsScope,
    name: &str,
    update: &mut dyn FnMut(Option<String>) -> Option<String>,
  ) -> Result<()> {
    let path = self.cfg_path(scope, name)?;
    let _process_guard = process_lock(&path);
    if let Some(dir) = path.parent() {
      fs::create_dir_all(dir)?;
    }
    let guard = Self::acquire_lock(&path)?;
    if let Some(content) = update(read_cfg_file(&path)?) {
      atomic_write_with(&path, &content, AtomicWriteOptions { fsync: true })?;
    }
    drop(guard);
    Ok(())
  }

  fn project_dir(&self) -> Option<&Path> {
    Some(&self.project_dir)
  }

  fn global_location(&self) -> Option<&Path> {
    Some(&self.global_path)
  }

  fn project_is_global(&self) -> bool {
    self.project_is_global
  }

  fn holding(&self, scope: SettingsScope) -> Holding {
    let link = fs::symlink_metadata(self.path(scope))
      .is_ok_and(|metadata| metadata.file_type().is_symlink());
    if link {
      Holding::Link
    } else {
      Holding::Plain
    }
  }
}

fn read_cfg_file(path: &Path) -> Result<Option<String>> {
  match fs::read_to_string(path) {
    Ok(text) => Ok(Some(text)),
    Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
    Err(error) => Err(anyhow!("cannot read {}: {error}", path.display())),
  }
}

#[derive(Debug, Default, Clone, Copy)]
pub struct AtomicWriteOptions {
  pub fsync: bool,
}

#[cfg(test)]
thread_local! {
    static OPT_IN_FSYNC: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
pub(crate) fn opt_in_fsync_calls() -> usize {
  OPT_IN_FSYNC.with(std::cell::Cell::get)
}

pub fn atomic_write_with(path: &Path, content: &str, options: AtomicWriteOptions) -> Result<()> {
  let temp = PathBuf::from(format!("{}.tmp{}", path.display(), std::process::id()));
  {
    let mut open = fs::OpenOptions::new();
    open.create(true).write(true).truncate(true);
    crate::platform::perms::set_private_mode(&mut open);
    let mut file = open.open(&temp)?;
    file.write_all(content.as_bytes())?;
    if options.fsync {
      #[cfg(test)]
      OPT_IN_FSYNC.with(|count| count.set(count.get() + 1));
      file.sync_all()?;
    }
  }
  std::fs::rename(&temp, path)?;
  if options.fsync {
    let parent = path
      .parent()
      .filter(|parent| !parent.as_os_str().is_empty())
      .unwrap_or_else(|| Path::new("."));
    crate::platform::fs::sync_directory(parent)?;
  }
  Ok(())
}

/// # Errors
pub fn realpath_if_present(path: &Path) -> Result<PathBuf> {
  match fs::canonicalize(path) {
    Ok(real) => return Ok(real),
    Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
    Err(error) => return Err(error.into()),
  }
  let mut current = path.to_path_buf();
  for _ in 0..32 {
    let Ok(target) = fs::read_link(&current) else {
      return Ok(current);
    };
    let parent = current.parent().unwrap_or_else(|| Path::new(""));
    current = fs::canonicalize(parent)
      .unwrap_or_else(|_| parent.to_path_buf())
      .join(target);
  }
  Err(anyhow!(
    "Too many symlink hops resolving {}",
    path.display()
  ))
}

#[derive(Default)]
pub struct InMemorySettingsStorage {
  global: Mutex<Option<String>>,
  project: Mutex<Option<String>>,
  cfgs: Mutex<HashMap<(SettingsScope, String), String>>,
}

impl SettingsStorage for InMemorySettingsStorage {
  fn with_lock(
    &self,
    scope: SettingsScope,
    update: &mut dyn FnMut(Option<String>) -> Option<String>,
  ) -> Result<()> {
    let slot = match scope {
      SettingsScope::Global => &self.global,
      SettingsScope::Project => &self.project,
    };
    let mut guard = slot.lock().unwrap();
    if let Some(next) = update(guard.clone()) {
      *guard = Some(next);
    }
    Ok(())
  }

  fn project_dir(&self) -> Option<&Path> {
    None
  }

  fn global_location(&self) -> Option<&Path> {
    None
  }

  fn project_is_global(&self) -> bool {
    false
  }

  fn holding(&self, _scope: SettingsScope) -> Holding {
    Holding::Plain
  }

  fn read_cfg(&self, scope: SettingsScope, name: &str) -> Result<Option<String>> {
    let name = plain_cfg_name(name)?;
    Ok(
      self
        .cfgs
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .get(&(scope, name.to_string()))
        .cloned(),
    )
  }

  fn with_cfg_lock(
    &self,
    scope: SettingsScope,
    name: &str,
    update: &mut dyn FnMut(Option<String>) -> Option<String>,
  ) -> Result<()> {
    let name = plain_cfg_name(name)?;
    let mut cfgs = self
      .cfgs
      .lock()
      .unwrap_or_else(std::sync::PoisonError::into_inner);
    let key = (scope, name.to_string());
    if let Some(next) = update(cfgs.get(&key).cloned()) {
      cfgs.insert(key, next);
    }
    Ok(())
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn in_memory_round_trip() {
    let storage = InMemorySettingsStorage::default();
    storage
      .with_lock(SettingsScope::Global, &mut |current| {
        assert_eq!(current, None);
        Some(r#"{ "theme": "eukhe" }"#.to_string())
      })
      .unwrap();
    storage
      .with_lock(SettingsScope::Global, &mut |current| {
        assert!(current.unwrap().contains("eukhe"));
        None
      })
      .unwrap();
  }

  #[test]
  fn file_storage_read_modify_write() {
    let dir = tempfile::tempdir().unwrap();
    let storage = FileSettingsStorage::new(dir.path().join("cwd"), dir.path().join("agent"));
    storage
      .with_lock(SettingsScope::Global, &mut |current| {
        assert_eq!(current, None);
        Some(r#"{ "defaultProvider": "local-inference" }"#.to_string())
      })
      .unwrap();
    let path = dir.path().join("agent").join("settings.json");
    let content = fs::read_to_string(&path).unwrap();
    assert!(content.contains("local-inference"));
    assert_eq!(crate::platform::perms::file_mode(&path), Some(0o600));
  }

  #[test]
  fn atomic_write_default_skips_fsync_and_opt_in_takes_exactly_one() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("state.json");

    let before = opt_in_fsync_calls();
    atomic_write_with(&path, "default bytes\n", AtomicWriteOptions::default()).unwrap();
    assert_eq!(
      opt_in_fsync_calls(),
      before,
      "TS-default write must not sync"
    );

    atomic_write_with(&path, "durable bytes\n", AtomicWriteOptions { fsync: true }).unwrap();
    assert_eq!(
      opt_in_fsync_calls(),
      before + 1,
      "the opt-in must sync once"
    );

    assert_eq!(fs::read_to_string(&path).unwrap(), "durable bytes\n");
    assert_eq!(crate::platform::perms::file_mode(&path), Some(0o600));
    let names: Vec<String> = fs::read_dir(path.parent().unwrap())
      .unwrap()
      .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
      .collect();
    assert_eq!(names, ["state.json".to_string()]);
  }

  #[test]
  fn settings_write_takes_exactly_one_fsync() {
    let dir = tempfile::tempdir().unwrap();
    let storage = FileSettingsStorage::new(dir.path().join("cwd"), dir.path().join("agent"));
    let document = "{ \"defaultProvider\": \"local-inference\" }";
    let before = opt_in_fsync_calls();
    storage
      .with_lock(SettingsScope::Global, &mut |_| Some(document.to_string()))
      .unwrap();
    assert_eq!(
      opt_in_fsync_calls(),
      before + 1,
      "the settings write must flush the temp file before the rename"
    );
    let path = dir.path().join("agent").join("settings.json");
    assert_eq!(fs::read_to_string(&path).unwrap(), document);
  }

  #[test]
  fn read_arm_serves_content_and_survives_writes() {
    let dir = tempfile::tempdir().unwrap();
    let storage = FileSettingsStorage::new(dir.path().join("cwd"), dir.path().join("agent"));
    let global = dir.path().join("agent").join("settings.json");
    assert_eq!(storage.read(SettingsScope::Global).unwrap(), None);
    assert!(!global.exists());
    storage
      .with_lock(SettingsScope::Global, &mut |current| {
        assert_eq!(current, None);
        Some(r#"{ "theme": "eukhe" }"#.to_string())
      })
      .unwrap();
    assert_eq!(
      storage.read(SettingsScope::Global).unwrap().as_deref(),
      Some(r#"{ "theme": "eukhe" }"#)
    );
    let other = FileSettingsStorage::new(dir.path().join("cwd"), dir.path().join("agent"));
    assert_eq!(
      other.read(SettingsScope::Global).unwrap().as_deref(),
      Some(r#"{ "theme": "eukhe" }"#)
    );
    std::fs::write(&global, r#"{ "theme": "dark" }"#).unwrap();
    assert_eq!(
      storage.read(SettingsScope::Global).unwrap().as_deref(),
      Some(r#"{ "theme": "dark" }"#)
    );
    let tmp = global.with_extension("json.tmp-ext");
    std::fs::write(&tmp, r#"{ "theme": "ink" }"#).unwrap();
    std::fs::rename(&tmp, &global).unwrap();
    assert_eq!(
      storage.read(SettingsScope::Global).unwrap().as_deref(),
      Some(r#"{ "theme": "ink" }"#)
    );
  }

  #[test]
  fn read_arm_error_matches_with_lock_read() {
    let dir = tempfile::tempdir().unwrap();
    let agent = dir.path().join("agent");
    std::fs::create_dir_all(agent.join("settings.json")).unwrap();
    let storage = FileSettingsStorage::new(dir.path().join("cwd"), &agent);
    assert!(storage.read(SettingsScope::Global).is_err());
  }

  #[test]
  fn read_arm_default_is_with_lock_read() {
    let storage = InMemorySettingsStorage::default();
    storage
      .with_lock(SettingsScope::Global, &mut |current| {
        let _ = current;
        Some(r#"{ "theme": "eukhe" }"#.to_string())
      })
      .unwrap();
    assert_eq!(
      storage.read(SettingsScope::Global).unwrap().as_deref(),
      Some(r#"{ "theme": "eukhe" }"#)
    );
    assert_eq!(storage.read(SettingsScope::Project).unwrap(), None);
  }

  #[test]
  fn relative_agent_dir_locks_and_loads() {
    let cwd = tempfile::tempdir().unwrap();
    let previous = std::env::current_dir().unwrap();
    std::env::set_current_dir(cwd.path()).unwrap();
    let relative = std::path::PathBuf::from("relative-agent");
    let storage = FileSettingsStorage::new(cwd.path(), &relative);
    let written = storage.with_lock(SettingsScope::Global, &mut |current| {
      assert_eq!(current, None);
      Some(r#"{ "theme": "eukhe" }"#.to_string())
    });
    let read = storage.with_lock(SettingsScope::Global, &mut |current| {
      assert!(current.unwrap().contains("eukhe"));
      None
    });
    std::env::set_current_dir(previous).unwrap();
    written.unwrap();
    read.unwrap();
    assert!(cwd.path().join(&relative).join("settings.json").exists());
  }
}
