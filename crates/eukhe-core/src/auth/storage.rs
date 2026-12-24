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
    match options.open(&self.auth_path) {
      Ok(mut file) => {
        use std::io::Write;
        let _ = file.write_all(b"{}");
      }
      Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
      Err(error) => return Err(error.into()),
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
    match fs::read_to_string(&self.auth_path) {
      Ok(content) => Ok(Some(content)),
      Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
      Err(error) => Err(
        anyhow::Error::new(error).context(format!("Failed to read {}", self.auth_path.display())),
      ),
    }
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
    return match broken {
      Some(error) => Err(error),
      None => Ok(None),
    };
  };
  match (config::rmw(read, edit), broken) {
    (Some(written), _) => Ok(Some(AuthStorageData(written.into_iter().collect()))),
    (None, Some(error)) => Err(error),
    (None, None) => anyhow::bail!("the compiled core refused a readable auth document"),
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn the_backends_over_one_document_share_its_refresh_flights() {
    let dir = tempfile::tempdir().unwrap();
    let first = FileAuthStorageBackend::new(dir.path().join("auth.json"));
    let second = FileAuthStorageBackend::new(dir.path().join("auth.json"));
    let other = FileAuthStorageBackend::new(dir.path().join("other.json"));
    assert_eq!(
      (
        Arc::ptr_eq(&first.flights(), &second.flights()),
        Arc::ptr_eq(&first.flights(), &other.flights())
      ),
      (true, false)
    );
  }

  struct Linked {
    _dirs: [tempfile::TempDir; 3],
    real: PathBuf,
    links: [PathBuf; 2],
  }

  fn linked_document() -> Linked {
    let dirs = [(); 3].map(|()| tempfile::tempdir().unwrap());
    let real = dirs[0].path().join("auth.json");
    fs::write(&real, "{}").unwrap();
    let links = [1, 2].map(|i| dirs[i].path().join("auth.json"));
    for link in &links {
      std::os::unix::fs::symlink(&real, link).unwrap();
    }
    Linked {
      _dirs: dirs,
      real,
      links,
    }
  }

  #[test]
  fn a_linked_auth_file_locks_the_real_file() {
    let Linked { _dirs, real, links } = linked_document();
    let link = &links[0];
    let backend = FileAuthStorageBackend::new(link);
    let mut seen = None;
    backend
      .with_lock(&mut |_| {
        seen = Some((
          crate::platform::lock_dir::LockDir::path_for(&real).is_dir(),
          crate::platform::lock_dir::LockDir::path_for(link).exists(),
        ));
        Ok(((), None))
      })
      .unwrap();
    assert_eq!(seen, Some((true, false)));
    let held = LockGuard::acquire(&real, STALE_AFTER).unwrap();
    let error = backend.with_lock(&mut |_| Ok(((), None))).unwrap_err();
    drop(held);
    assert!(
      error
        .to_string()
        .starts_with("Failed to acquire auth storage lock"),
      "{error}"
    );
  }

  #[test]
  fn auth_files_linked_to_one_document_share_its_refresh_flights() {
    let Linked { _dirs, real, links } = linked_document();
    let first = FileAuthStorageBackend::new(&links[0]);
    let second = FileAuthStorageBackend::new(&links[1]);
    let own = FileAuthStorageBackend::new(&real);
    assert_eq!(
      (
        Arc::ptr_eq(&first.flights(), &second.flights()),
        Arc::ptr_eq(&first.flights(), &own.flights())
      ),
      (true, true)
    );
  }

  #[test]
  fn auth_files_linked_to_one_document_take_turns_in_one_process() {
    let Linked { _dirs, links, .. } = linked_document();
    let [first, second] = links.map(FileAuthStorageBackend::new);
    let done = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let (entered, inside) = std::sync::mpsc::channel();
    let holder = std::thread::spawn({
      let done = Arc::clone(&done);
      move || {
        first
          .with_lock(&mut |_| {
            entered.send(()).unwrap();
            std::thread::sleep(std::time::Duration::from_millis(400));
            done.store(true, std::sync::atomic::Ordering::SeqCst);
            Ok(((), None))
          })
          .unwrap();
      }
    });
    inside.recv().unwrap();
    let mut after_first = None;
    let result = second.with_lock(&mut |_| {
      after_first = Some(done.load(std::sync::atomic::Ordering::SeqCst));
      Ok(((), None))
    });
    holder.join().unwrap();
    result.unwrap();
    assert_eq!(after_first, Some(true));
  }

  #[test]
  fn file_backend_round_trip_and_modes() {
    let dir = tempfile::tempdir().unwrap();
    let backend = FileAuthStorageBackend::new(dir.path().join("auth.json"));
    backend
      .with_lock(&mut |current| {
        assert_eq!(current.as_deref(), Some("{}"));
        Ok((
          (),
          Some(r#"{ "local-inference": { "type": "api_key", "key": "sk" } }"#.to_string()),
        ))
      })
      .unwrap();
    let path = dir.path().join("auth.json");
    assert_eq!(crate::platform::perms::file_mode(&path), Some(0o600));
    let data = parse_storage_data(Some(&fs::read_to_string(&path).unwrap())).unwrap();
    assert!(data.credential("local-inference").is_some());
  }

  #[test]
  fn auth_write_takes_exactly_one_fsync() {
    let dir = tempfile::tempdir().unwrap();
    let backend = FileAuthStorageBackend::new(dir.path().join("auth.json"));
    let document = r#"{ "local-inference": { "type": "api_key", "key": "sk" } }"#;
    let before = crate::settings::storage::opt_in_fsync_calls();
    backend
      .with_lock(&mut |_| Ok(((), Some(document.to_string()))))
      .unwrap();
    assert_eq!(
      crate::settings::storage::opt_in_fsync_calls(),
      before + 1,
      "the auth write must flush the temp file before the rename"
    );
    assert_eq!(
      fs::read_to_string(dir.path().join("auth.json")).unwrap(),
      document
    );
  }

  #[test]
  fn parse_rejects_non_object() {
    assert!(parse_storage_data(Some("[1,2]")).is_err());
    assert_eq!(
      parse_storage_data(None).unwrap().keys(),
      Vec::<String>::new()
    );
  }

  #[test]
  fn read_creates_the_document_like_with_lock() {
    let dir = tempfile::tempdir().unwrap();
    let backend = FileAuthStorageBackend::new(dir.path().join("auth.json"));
    assert_eq!(backend.read().unwrap().as_deref(), Some("{}"));
    assert!(dir.path().join("auth.json").is_file());
  }

  #[test]
  fn read_hits_do_not_run_the_lock_protocol() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("auth.json");
    let backend = FileAuthStorageBackend::new(&path);
    backend.read().unwrap();
    let backend2 = FileAuthStorageBackend::new(&path);
    assert_eq!(backend2.read().unwrap().as_deref(), Some("{}"));
    assert!(
      !crate::platform::lock_dir::LockDir::path_for(&path).exists(),
      "a read hit leaves no lock artifact"
    );
  }

  #[test]
  fn read_sees_external_atomic_writes() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("auth.json");
    let backend = FileAuthStorageBackend::new(&path);
    backend.read().unwrap();
    let temp = dir.path().join("external.tmp");
    fs::write(&temp, r#"{ "written": "externally" }"#).unwrap();
    fs::rename(&temp, &path).unwrap();
    assert_eq!(
      backend.read().unwrap().as_deref(),
      Some(r#"{ "written": "externally" }"#)
    );
  }

  #[test]
  fn read_sees_external_in_place_writes() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("auth.json");
    let backend = FileAuthStorageBackend::new(&path);
    backend.read().unwrap();
    fs::write(&path, r#"{ "rewritten": "in place" }"#).unwrap();
    assert_eq!(
      backend.read().unwrap().as_deref(),
      Some(r#"{ "rewritten": "in place" }"#)
    );
  }

  #[test]
  fn read_hits_serve_the_validated_copy_under_a_foreign_holder() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("auth.json");
    let backend = FileAuthStorageBackend::new(&path);
    assert_eq!(backend.read().unwrap().as_deref(), Some("{}"));
    fs::create_dir(crate::platform::lock_dir::LockDir::path_for(&path)).unwrap();
    assert_eq!(backend.read().unwrap().as_deref(), Some("{}"));
    fs::remove_dir(crate::platform::lock_dir::LockDir::path_for(&path)).unwrap();
  }

  #[test]
  fn a_read_miss_under_a_held_lock_serves_the_whole_document() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("auth.json");
    let document = r#"{ "anthropic": { "type": "api_key", "key": "sk" } }"#;
    fs::write(&path, document).unwrap();
    let lock = crate::platform::lock_dir::LockDir::path_for(&fs::canonicalize(&path).unwrap());
    fs::create_dir(&lock).unwrap();
    let backend = FileAuthStorageBackend::new(&path);
    let whole = backend.read().map_err(|error| error.to_string());
    fs::write(&path, "").unwrap();
    let torn = backend.read().map_err(|error| error.to_string());
    fs::remove_dir(&lock).unwrap();
    assert_eq!(
      (whole, torn),
      (
        Ok(Some(document.to_string())),
        Err(format!(
          "Failed to acquire auth storage lock: Lock file is already being held: {}",
          lock.display()
        ))
      )
    );
  }

  #[test]
  fn read_sees_this_process_with_lock_writes() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("auth.json");
    let backend = FileAuthStorageBackend::new(&path);
    backend.read().unwrap();
    backend
      .with_lock(&mut |current| {
        assert_eq!(current.as_deref(), Some("{}"));
        Ok(((), Some(r#"{ "written": "locally" }"#.to_string())))
      })
      .unwrap();
    assert_eq!(
      backend.read().unwrap().as_deref(),
      Some(r#"{ "written": "locally" }"#)
    );
  }
}
