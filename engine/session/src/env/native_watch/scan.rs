use std::collections::{HashMap, HashSet};
use std::fs::{self, Metadata};
use std::io;
use std::os::unix::fs::MetadataExt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use sha2::{Digest, Sha256};

use super::paths::{ancestors_of, join};
use crate::env::native::{mtime_ms, read_names};
use crate::env::node_error::{fs_error, uv_code};
use crate::env::{FileError, FileErrorCode};

const HASH_MAX_BYTES: u64 = 256 * 1024;
const HASH_RECENT_MS: f64 = 5000.0;

#[derive(Debug)]
pub(super) struct ResolvedTarget {
  pub(super) path: String,
  pub(super) recursive: bool,
  pub(super) hidden: bool,
  pub(super) names: HashSet<String>,
}

impl ResolvedTarget {
  pub(super) fn excluded(&self, name: &str) -> bool {
    (self.hidden && name.starts_with('.')) || self.names.contains(name)
  }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum EntryKind {
  File,
  Directory,
  Symlink,
  Other,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Entry {
  pub(super) kind: EntryKind,
  pub(super) dev: u64,
  pub(super) ino: u64,
  pub(super) size: u64,
  pub(super) mtime_ms: f64,
  pub(super) hash: Option<String>,
}

pub(super) type Snapshot = HashMap<String, Entry>;

pub(super) struct Scan {
  pub(super) snapshot: Snapshot,
  pub(super) linked_files: Vec<String>,
}

fn is_denied(error: &io::Error) -> bool {
  matches!(uv_code(error), "EACCES" | "EPERM")
}

fn kind_of(metadata: &Metadata) -> EntryKind {
  let file_type = metadata.file_type();
  if file_type.is_file() {
    EntryKind::File
  } else if file_type.is_dir() {
    EntryKind::Directory
  } else if file_type.is_symlink() {
    EntryKind::Symlink
  } else {
    EntryKind::Other
  }
}

#[expect(
  clippy::cast_precision_loss,
  reason = "Date.now() is a double; milliseconds since the epoch stay far below 2^53"
)]
fn now_ms() -> f64 {
  SystemTime::now().duration_since(UNIX_EPOCH).map_or_else(
    |before| -(before.duration().as_millis() as f64),
    |elapsed| elapsed.as_millis() as f64,
  )
}

fn entry_of(metadata: &Metadata, hash: Option<String>) -> Entry {
  let kind = kind_of(metadata);
  let (size, mtime_ms) = if kind == EntryKind::Directory {
    (0, 0.0)
  } else {
    (metadata.size(), mtime_ms(metadata))
  };
  Entry {
    kind,
    dev: metadata.dev(),
    ino: metadata.ino(),
    size,
    mtime_ms,
    hash,
  }
}

pub(super) fn scan(
  targets: &[ResolvedTarget],
  polling: &AtomicBool,
  max_directories: usize,
) -> Result<Scan, FileError> {
  let mut scanner = Scanner {
    polling,
    max_directories,
    snapshot: HashMap::new(),
    linked_files: Vec::new(),
    counted: HashSet::new(),
    traversed: HashSet::new(),
    listed: HashMap::new(),
  };
  for (index, target) in targets.iter().enumerate() {
    for ancestor in ancestors_of(&target.path) {
      if scanner.snapshot.contains_key(&ancestor) {
        continue;
      }
      if let Ok(metadata) = fs::symlink_metadata(&ancestor) {
        let entry = Entry {
          size: 0,
          mtime_ms: 0.0,
          ..entry_of(&metadata, None)
        };
        scanner.snapshot.insert(ancestor, entry);
      }
    }
    let metadata = match fs::metadata(&target.path) {
      Ok(metadata) => metadata,
      Err(error) if is_denied(&error) => return Err(fs_error(error, "stat", &target.path)),
      Err(_) => continue,
    };
    scanner.record(&target.path, &metadata);
    if metadata.is_file()
      && fs::symlink_metadata(&target.path).is_ok_and(|metadata| metadata.file_type().is_symlink())
      && !scanner.linked_files.contains(&target.path)
    {
      scanner.linked_files.push(target.path.clone());
    }
    if metadata.is_dir() {
      scanner.count_directory(&target.path)?;
      scanner.scan_directory(index, target)?;
    }
  }
  Ok(Scan {
    snapshot: scanner.snapshot,
    linked_files: scanner.linked_files,
  })
}

struct Scanner<'a> {
  polling: &'a AtomicBool,
  max_directories: usize,
  snapshot: Snapshot,
  linked_files: Vec<String>,
  counted: HashSet<String>,
  traversed: HashSet<(usize, String)>,
  listed: HashMap<String, EntryKind>,
}

impl Scanner<'_> {
  fn count_directory(&mut self, path: &str) -> Result<(), FileError> {
    self.counted.insert(path.to_owned());
    if self.counted.len() > self.max_directories {
      return Err(FileError::new(
        FileErrorCode::Invalid,
        format!("Watched paths exceed {} directories", self.max_directories),
        None,
      ));
    }
    Ok(())
  }

  fn record(&mut self, path: &str, metadata: &Metadata) {
    let mut hash = None;
    if self.polling.load(Ordering::SeqCst)
      && metadata.is_file()
      && metadata.size() <= HASH_MAX_BYTES
      && now_ms() - mtime_ms(metadata) < HASH_RECENT_MS
    {
      hash = fs::read(path)
        .ok()
        .map(|content| format!("{:x}", Sha256::digest(content)));
    }
    self
      .snapshot
      .insert(path.to_owned(), entry_of(metadata, hash));
  }

  fn list(
    &mut self,
    index: usize,
    target: &ResolvedTarget,
    directory: &str,
  ) -> Result<Option<Vec<String>>, FileError> {
    if !self.traversed.insert((index, directory.to_owned())) {
      return Ok(None);
    }
    read_names(directory).map(Some).or_else(|error| {
      // The watched directory itself must be readable; below it, unreadable
      // directories are skipped.
      if matches!(uv_code(&error), "ENOENT" | "ENOTDIR")
        || (directory != target.path && is_denied(&error))
      {
        Ok(None)
      } else {
        Err(fs_error(error, "scandir", directory))
      }
    })
  }

  fn scan_directory(&mut self, index: usize, target: &ResolvedTarget) -> Result<(), FileError> {
    let mut stack: Vec<(String, std::vec::IntoIter<String>)> = Vec::new();
    if let Some(names) = self.list(index, target, &target.path)? {
      stack.push((target.path.clone(), names.into_iter()));
    }
    while let Some((directory, names)) = stack.last_mut() {
      let Some(name) = names.next() else {
        stack.pop();
        continue;
      };
      if target.excluded(&name) {
        continue;
      }
      let path = join(directory, &name);
      let kind = if let Some(kind) = self.listed.get(&path) {
        *kind
      } else {
        let Ok(metadata) = fs::symlink_metadata(&path) else {
          continue;
        };
        let kind = kind_of(&metadata);
        self.listed.insert(path.clone(), kind);
        if !self.snapshot.contains_key(&path) {
          self.record(&path, &metadata);
        }
        kind
      };
      if target.recursive && kind == EntryKind::Directory {
        self.count_directory(&path)?;
        if let Some(names) = self.list(index, target, &path)? {
          stack.push((path, names.into_iter()));
        }
      }
    }
    Ok(())
  }
}

#[cfg(target_os = "linux")]
const UNRELIABLE_FILE_SYSTEMS: [nix::sys::statfs::FsType; 12] = {
  use nix::sys::statfs::FsType;
  [
    FsType(0x6969),
    FsType(0x517b),
    FsType(0xff53_4d42),
    FsType(0xfe53_4d42),
    FsType(0x6573_5546),
    FsType(0x0102_1997),
    FsType(0x0bd0_0bd0),
    FsType(0x4750_4653),
    FsType(0x00c3_6400),
    FsType(0x5346_414f),
    FsType(0x6b41_4653),
    FsType(0x5dca_2df5),
  ]
};

#[cfg(target_os = "linux")]
pub(super) fn any_unreliable(paths: &[String]) -> bool {
  for path in paths {
    for candidate in std::iter::once(path.clone()).chain(ancestors_of(path)) {
      let Ok(info) = nix::sys::statfs::statfs(candidate.as_str()) else {
        continue;
      };
      if UNRELIABLE_FILE_SYSTEMS.contains(&info.filesystem_type()) {
        return true;
      }
      break;
    }
  }
  false
}

#[cfg(target_os = "macos")]
pub(super) fn any_unreliable(_paths: &[String]) -> bool {
  false
}
