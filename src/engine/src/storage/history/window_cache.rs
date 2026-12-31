use super::window::{WindowReadStats, WindowStats};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs::{File, Metadata};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Generation {
  len: u64,
  dev: u64,
  ino: u64,
  mtime: i64,
  mtime_ns: i64,
  ctime: i64,
  ctime_ns: i64,
}
impl Generation {
  pub(super) fn of(meta: &Metadata) -> Self {
    use std::os::unix::fs::MetadataExt;
    Self {
      len: meta.len(),
      dev: meta.dev(),
      ino: meta.ino(),
      mtime: meta.mtime(),
      mtime_ns: meta.mtime_nsec(),
      ctime: meta.ctime(),
      ctime_ns: meta.ctime_nsec(),
    }
  }
  pub(super) fn valid(&self, file: &File, path: &Path) -> io::Result<bool> {
    Ok(*self == Self::of(&file.metadata()?) && *self == Self::of(&std::fs::metadata(path)?))
  }
}
pub(super) const SNAPSHOT_VERSION: u32 = 8;

#[derive(Clone, Serialize, Deserialize)]
// The mirrored TS API shape is deliberate (the booleans are the
// product's own surface, not a refactor target).
#[allow(clippy::struct_excessive_bools)]
pub(super) struct Snapshot {
  pub version: u32,
  pub generation: Generation,
  pub header: String,
  pub header_bytes: u64,
  pub start: u64,
  pub leaf: String,
  pub thinking: String,
  pub thinking_present: bool,
  pub tier: Option<eukhe_types::ai::ServiceTier>,
  pub tier_present: bool,
  pub model: Option<(String, String)>,
  pub boundary_model: Option<(String, String)>,
  pub metadata: Vec<String>,
  pub message_count: usize,
  pub compaction_count: usize,
  pub stats: WindowStats,
  pub first_user: Option<serde_json::Value>,
  #[serde(default)]
  pub anthropic_warning_shown: bool,
  pub non_bootstrap: bool,
  #[serde(default)]
  pub retained_whole_file: bool,
}
fn cache_path(path: &Path) -> PathBuf {
  path.with_extension("window-cache.json")
}

#[derive(Clone)]
struct LiveSnapshot {
  snapshot: Snapshot,
  encoded_bytes: u64,
}

static LIVE_SNAPSHOTS: LazyLock<Mutex<HashMap<PathBuf, LiveSnapshot>>> =
  LazyLock::new(|| Mutex::new(HashMap::new()));

pub(super) fn load(path: &Path, file: &File, stats: &mut WindowReadStats) -> Option<Snapshot> {
  let live = LIVE_SNAPSHOTS.lock().ok()?.get(path).cloned();
  if let Some(LiveSnapshot {
    snapshot,
    encoded_bytes,
  }) = live
  {
    if snapshot.version == SNAPSHOT_VERSION && snapshot.generation.valid(file, path).ok()? {
      stats.cache_bytes += encoded_bytes;
      return Some(snapshot);
    }
    LIVE_SNAPSHOTS.lock().ok()?.remove(path);
  }
  let data = std::fs::read(cache_path(path)).ok()?;
  stats.cache_bytes += data.len() as u64;
  let snapshot: Snapshot = serde_json::from_slice(&data).ok()?;
  if snapshot.version != SNAPSHOT_VERSION || !snapshot.generation.valid(file, path).ok()? {
    return None;
  }
  LIVE_SNAPSHOTS.lock().ok()?.insert(
    path.to_owned(),
    LiveSnapshot {
      snapshot: snapshot.clone(),
      encoded_bytes: data.len() as u64,
    },
  );
  Some(snapshot)
}
#[cfg(test)]
pub(super) fn evict_live_snapshot(path: &Path) {
  if let Ok(mut snapshots) = LIVE_SNAPSHOTS.lock() {
    snapshots.remove(path);
  }
}

pub(super) fn save(path: &Path, snapshot: &Snapshot) -> io::Result<()> {
  let temp = path.with_extension(format!("window-cache-{}.tmp", uuid::Uuid::new_v4()));
  let result: io::Result<u64> = (|| {
    let file = std::fs::OpenOptions::new()
      .write(true)
      .create_new(true)
      .open(&temp)?;
    let mut file = io::BufWriter::new(file);
    serde_json::to_writer(&mut file, snapshot)?;
    file.flush()?;
    let encoded_bytes = file.get_ref().metadata()?.len();
    std::fs::rename(&temp, cache_path(path))?;
    Ok(encoded_bytes)
  })();
  let encoded_bytes = result.inspect_err(|_| {
    let _ = std::fs::remove_file(temp);
  })?;
  if let Ok(mut snapshots) = LIVE_SNAPSHOTS.lock() {
    snapshots.insert(
      path.to_owned(),
      LiveSnapshot {
        snapshot: snapshot.clone(),
        encoded_bytes,
      },
    );
  }
  Ok(())
}

/// # Errors
pub fn flush(path: &Path) -> io::Result<()> {
  let live = LIVE_SNAPSHOTS
    .lock()
    .ok()
    .and_then(|snapshots| snapshots.get(path).cloned());
  if let Some(live) = live {
    save(path, &live.snapshot)
  } else {
    Ok(())
  }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AppendOwnership {
  SessionLeaseHeld,
  Unleased,
}

pub(super) mod float_bits {
  use serde::{Deserialize, Deserializer, Serializer};
  // serde's `serialize_with` contract pins `&T` - the lint's by-value
  // form would not be callable as a serde attribute helper.
  #[allow(clippy::trivially_copy_pass_by_ref)]
  pub fn serialize<S: Serializer>(value: &f64, serializer: S) -> Result<S::Ok, S::Error> {
    serializer.serialize_u64(value.to_bits())
  }
  pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<f64, D::Error> {
    u64::deserialize(deserializer).map(f64::from_bits)
  }
}
