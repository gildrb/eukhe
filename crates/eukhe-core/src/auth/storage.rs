use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard, OnceLock};

use anyhow::Result;
use eukhe_bend::rules::config;

use super::flight::RefreshFlights;
use super::types::AuthStorageData;

/// The auth document's file name in the agent dir.
pub const AUTH_FILE_NAME: &str = "auth.json";

/// Locked read/modify/write over the auth document. `update` returns
/// `(result, next)`; `next: Some` writes it back atomically.
pub trait AuthStorageBackend: Send + Sync {
  /// The document's current content, exactly what [`Self::with_lock`]'s
  /// read arm would deliver, without a write-back channel. Implementations
  /// may serve a process-cached copy validated against the file as it
  /// stands; `FileAuthStorageBackend` does (the TS product keeps one
  /// `AuthStorage` per session and reads its in-memory snapshot, so its
  /// per-turn path takes no lock at all, while this port rebuilds the
  /// storage per call and would otherwise pay the full lock cycle each
  /// time). Writers must still go through [`Self::with_lock`], whose
  /// read-modify-write file protocol is untouched.
  ///
  /// # Errors
  ///
  /// Returns an error when preparing or locking the document fails, as
  /// `with_lock` would. Returns an error when the document exists but
  /// cannot be read. Only a missing document is `Ok(None)`.
  fn read(&self) -> Result<Option<String>> {
    let mut content = None;
    self.with_lock(&mut |current| {
      content = current;
      Ok(((), None))
    })?;
    Ok(content)
  }

  /// # Errors
  ///
  /// Returns an error when the backend fails to acquire its lock, when
  /// the `update` callback fails, or when preparing or writing the auth
  /// document fails. Returns an error when the document exists but cannot
  /// be read; then `update` does not run. Only a missing document reaches
  /// `update` as `None`.
  fn with_lock(
    &self,
    update: &mut dyn FnMut(Option<String>) -> Result<((), Option<String>)>,
  ) -> Result<()>;

  /// The OAuth refresh flights of this document. Every backend over one
  /// document answers the same flights, so the callers in this process
  /// that refresh one provider's credential share one token fetch.
  fn flights(&self) -> Arc<RefreshFlights>;

  /// The name of the document in messages: the file path, or a label for
  /// a backend without a file.
  fn location(&self) -> String;
}

use crate::platform::lock_dir::LockDir as LockGuard;

/// Staleness for the sync auth lock (TS proper-lockfile default: 10s).
const STALE_AFTER: std::time::Duration = std::time::Duration::from_secs(10);

/// Staleness for the refresh lock: past an OAuth refresh's own timeout
/// (15 s, pi-ai's `DEFAULT_OAUTH_REFRESH_TIMEOUT_MS`), so only a crashed
/// holder's lock is this old.
const REFRESH_STALE_AFTER: std::time::Duration = std::time::Duration::from_secs(20);

/// How a credential change waits for another holder of the refresh lock:
/// 500 attempts 50 ms apart, 25 s, past [`REFRESH_STALE_AFTER`], so a
/// crashed holder's lock is reclaimed within the wait.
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

  /// The agent dir holds the credentials: when it is missing, it (and
  /// its missing parents) is created with mode 0700, in one step. The
  /// daemon sets 0700 on an existing agent dir at each start.
  fn ensure_parent_dir(&self) -> Result<()> {
    if let Some(dir) = self.auth_path.parent() {
      crate::platform::perms::create_dir_all_private(dir)?;
    }
    Ok(())
  }

  /// Exclusive create: a racing initializer must never replace saved
  /// credentials.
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

  /// The document's real file: every lock and process-wide map of a
  /// document is keyed by it. TS `acquireLockSyncWithRetry` takes
  /// proper-lockfile's lock with its default `realpath: true`, which locks
  /// `realpath(file).lock`, "so symlinked aliases of auth.json share one
  /// lock" (TS #11655): an agent dir whose auth.json links to a shared
  /// document (`~/.eukhe/auth.json` -> `~/.pi/agent/auth.json`) and the
  /// document's own dir must never refresh one OAuth token at once. A
  /// missing document is created first (agent dir 0700, then the
  /// exclusive-create initializer), as every locked read and write did,
  /// so a document is keyed by one path from its first use.
  fn document(&self) -> Result<PathBuf> {
    if let Ok(real) = fs::canonicalize(&self.auth_path) {
      return Ok(real);
    }
    self.ensure_parent_dir()?;
    self.ensure_file_exists()?;
    super::super::settings::storage::realpath_if_present(&self.auth_path)
  }

  /// TS `acquireLockSyncWithRetry` on the document's real file `real`:
  /// 10 attempts, 20ms apart, retrying only contention (ELOCKED); other
  /// errors fail fast. Contention past the last attempt is the
  /// `WouldBlock` error that names the held lock.
  fn acquire_lock(real: &Path) -> std::io::Result<LockGuard> {
    LockGuard::acquire_retrying(real, STALE_AFTER, 10, std::time::Duration::from_millis(20))
  }

  /// The document's refresh lock (`<real file>.refresh.lock`), held by a
  /// credential store across one change of a stored credential, an OAuth
  /// refresh's network round trip included: across processes one refresh
  /// of the document runs at a time, and the next holder re-reads the
  /// document and finds the refreshed token instead of refreshing again.
  /// It is not the document's lock, so reads and writes of the document
  /// never wait for a refresh. A holder is waited for up to 25 s
  /// ([`REFRESH_LOCK_ATTEMPTS`]); one older than [`REFRESH_STALE_AFTER`]
  /// crashed and is reclaimed.
  ///
  /// # Errors
  ///
  /// A lock still held after the wait, as the auth storage lock's error;
  /// any other failure to prepare or take it.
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

  /// Read the document under the lock. Only a missing file is `None`.
  /// Any other read failure is an error.
  fn read_current(&self) -> Result<Option<String>> {
    crate::platform::fs::missing(fs::read_to_string(&self.auth_path)).map_err(|error| {
      anyhow::Error::new(error).context(format!("Failed to read {}", self.auth_path.display()))
    })
  }
}

/// The error of a failed [`FileAuthStorageBackend::acquire_lock`]: held
/// lock contention says so and names the lock; any other failure as is.
fn lock_failure(error: std::io::Error) -> anyhow::Error {
  if error.kind() == std::io::ErrorKind::WouldBlock {
    anyhow::anyhow!("Failed to acquire auth storage lock: {error}")
  } else {
    error.into()
  }
}

/// Same-process serialization for one auth document.
///
/// The TS product runs its synchronous auth lock on a single thread, so two
/// `acquireLockSyncWithRetry` calls in one process can never contend: the
/// 10x20ms retry only ever fires against another process. The Rust engine
/// is threaded, and two threads racing the same document pay the full TS
/// retry sleep against each other (a fresh session's first turn resolves
/// its model while a concurrent read holds the lock). A process-local
/// mutex keyed by the document's real file
/// ([`FileAuthStorageBackend::document`], so two agent dirs linked to one
/// document share it) serializes same-process callers for the
/// microseconds the small read/modify/write holds; the file protocol
/// and its retry semantics are untouched, so a foreign holder (another
/// process) still surfaces `WouldBlock` and still takes the 10x20ms
/// retry. Each document's mutex is created once and lives for the process
/// (a handful of documents per process, a `Mutex<()>` each).
///
/// The mutex is a leaf: the locked section performs only the document's
/// own filesystem operations and the caller's `update` callback, and no
/// callback re-enters `with_lock`. Poisoning cannot wedge later reads: the
/// file protocol is the correctness mechanism, so a poisoned mutex is
/// recovered instead of propagated.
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

/// The stat identity a cached read is validated against: device, inode,
/// mtime (nanoseconds), and length. Every writer the protocol knows either
/// replaces the document by atomic rename (a new inode) or rewrites it in
/// place (a new mtime), so a matching identity means the cached content is
/// byte-identical to what a locked read would return right now.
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

/// One validated document read held in the process-wide read-through cache.
struct CachedRead {
  identity: FileIdentity,
  content: String,
}

/// Validated content per auth document (keyed by its real file, like the
/// process-lock registry), process-wide: the read-through cache for
/// [`FileAuthStorageBackend::read`]. Entries live for the process
/// (a handful of small documents per process, mirroring the process-lock
/// registry's lifetime policy); a stat identity that no longer matches
/// simply misses and re-reads, so entries never outlive their file.
static READ_CACHE: OnceLock<Mutex<HashMap<PathBuf, CachedRead>>> = OnceLock::new();

/// The process-wide read-through cache, created on first use.
fn read_cache() -> &'static Mutex<HashMap<PathBuf, CachedRead>> {
  READ_CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

impl AuthStorageBackend for FileAuthStorageBackend {
  /// The consolidated read arm: on a cache hit, the document's real
  /// path, one `stat` and the cached content (no lock protocol at all —
  /// the TS session's own per-turn reads take no lock either); on a
  /// miss, the full locked protocol cycle, byte-identical to
  /// `with_lock`'s read arm, which also populates the cache. The
  /// same-process mutex still orders this against in-process writers
  /// (see [`process_lock`]), and an external write changes the stat
  /// identity, so the next read misses and re-reads fresh. A lock held
  /// past the retry budget does not fail a miss: it serves and caches
  /// the document as it stands when that is a whole document.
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
    // Miss: the full protocol read — the lock protocol is unchanged.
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

  /// One per document, keyed by its real file, kept for the process, as
  /// the process-lock registry ([`process_lock`]) keeps its mutexes: two
  /// agent dirs linked to one document refresh its tokens in one flight.
  /// A document that cannot be resolved keys by its path.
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

/// Parse an auth document; invalid JSON or a non-object root is a load error
/// (the TS throws too). `None` is a missing document: it parses as the
/// empty document. Do not pass `None` for a document that failed to read.
///
/// # Errors
///
/// Returns an error when the content is not valid JSON or its root is not a
/// JSON object. Empty content parses as the default, empty document.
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

/// One locked write of the auth document `content` (read under the lock;
/// `None` or empty: no document): `decide` picks the edit of one provider's
/// entry from the document as read (an empty one when it is missing or
/// does not parse), and the compiled core decides what to write
/// (`laws/config.bend`: a document that does not parse is never written,
/// every other entry stays). `Ok(None)`: `decide` picked no edit.
///
/// # Errors
///
/// The content is not valid JSON or its root is not a JSON object (the
/// core refuses the edit; with no edit the read's error stands).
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
