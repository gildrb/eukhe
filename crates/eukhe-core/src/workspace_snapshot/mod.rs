pub(crate) mod git;
mod manifest;
#[cfg(test)]
mod tests;
mod verify;

pub use manifest::{Baseline, CapturedEntry, ExcludeReason, ExcludedEntry, SnapshotManifest};
pub use verify::verify_workspace_snapshot;

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use sha1::{Digest as Sha1Digest, Sha1};
use sha2::Sha256;

use git::{GitStatus, HeadTreeEntry, StatusEntry};
use manifest::{
  is_safe_relative_path, symlink_target_stays_inside, BLOBS_DIR, MANIFEST_FILE, MANIFEST_VERSION,
};

const SHA256_OID_HEX_LEN: usize = 64;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SnapshotLimits {
  pub max_entries: usize,
  pub max_total_bytes: u64,
  pub max_file_bytes: u64,
  pub max_baseline_entries: usize,
  pub git_timeout_ms: u64,
}

impl Default for SnapshotLimits {
  /// 20,000 delta entries, 100,000 baseline paths, 512 MiB total
  /// captured content, 64 MiB per file, 10s per git call.
  fn default() -> Self {
    Self {
      max_entries: 20_000,
      max_total_bytes: 512 * 1024 * 1024,
      max_file_bytes: 64 * 1024 * 1024,
      max_baseline_entries: 100_000,
      git_timeout_ms: 10_000,
    }
  }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BaselineMode {
  HeadTree,
  External,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorkspaceSnapshot {
  pub staging_dir: PathBuf,
  pub manifest_path: PathBuf,
  pub manifest: SnapshotManifest,
}

#[derive(Debug, thiserror::Error)]
pub enum SnapshotError {
  #[error("{} is not a git worktree: {detail}", path.display())]
  NotAWorktree { path: PathBuf, detail: String },
  #[error("git failed: {detail}")]
  Git { detail: String },
  #[error("malformed git status output: {detail}")]
  MalformedStatus { detail: String },
  #[error("staging directory {} exists and is not empty", path.display())]
  StagingDirNotEmpty { path: PathBuf },
  #[error("staging directory {} lies inside the snapshotted worktree", path.display())]
  StagingDirInsideWorktree { path: PathBuf },
  #[error("snapshot limit exceeded ({limit}): {detail}")]
  Limit { limit: String, detail: String },
  #[error("worktree changed during capture: {detail}")]
  ConcurrentMutation { detail: String },
  #[error("io error at {}: {source}", path.display())]
  Io {
    path: PathBuf,
    source: std::io::Error,
  },
  #[error("manifest at {} is invalid: {detail}", path.display())]
  Manifest { path: PathBuf, detail: String },
  #[error("snapshot at {} failed verification: {detail}", staging_dir.display())]
  Verification {
    staging_dir: PathBuf,
    detail: String,
  },
}

/// # Errors
#[tracing::instrument(
    level = "debug",
    name = "workspace_snapshot_create",
    skip_all,
    fields(root = %root.display())
)]
pub async fn create_workspace_snapshot(
  root: &Path,
  staging_dir: &Path,
  baseline_mode: BaselineMode,
  limits: &SnapshotLimits,
) -> Result<WorkspaceSnapshot, SnapshotError> {
  let worktree_root = git::resolve_worktree_root(root, limits.git_timeout_ms).await?;
  prepare_staging_dir(staging_dir, &worktree_root)?;
  let status = git::read_worktree_status(&worktree_root, limits.git_timeout_ms).await?;
  let head_tree =
    if let (Some(commit), BaselineMode::HeadTree) = (&status.head_commit, baseline_mode) {
      Some(git::read_head_tree(&worktree_root, commit, limits.git_timeout_ms).await?)
    } else {
      None
    };
  let manifest = build_manifest(
    &worktree_root,
    staging_dir,
    status,
    head_tree.as_deref(),
    limits,
  )?;
  let manifest_path = write_manifest(staging_dir, &manifest)?;
  Ok(WorkspaceSnapshot {
    staging_dir: staging_dir.to_path_buf(),
    manifest_path,
    manifest,
  })
}

fn prepare_staging_dir(staging_dir: &Path, worktree_root: &Path) -> Result<(), SnapshotError> {
  crate::platform::perms::create_dir_all_private(staging_dir)
    .map_err(|error| io_error(staging_dir, error))?;
  let is_empty = std::fs::read_dir(staging_dir)
    .map_err(|error| io_error(staging_dir, error))?
    .next()
    .is_none();
  if !is_empty {
    return Err(SnapshotError::StagingDirNotEmpty {
      path: staging_dir.to_path_buf(),
    });
  }
  tighten_private(staging_dir)?;
  let staging_canonical = staging_dir
    .canonicalize()
    .map_err(|error| io_error(staging_dir, error))?;
  let root_canonical = worktree_root
    .canonicalize()
    .map_err(|error| io_error(worktree_root, error))?;
  if staging_canonical != root_canonical && staging_canonical.starts_with(&root_canonical) {
    return Err(SnapshotError::StagingDirInsideWorktree {
      path: staging_dir.to_path_buf(),
    });
  }
  Ok(())
}

fn build_manifest(
  worktree_root: &Path,
  staging_dir: &Path,
  status: GitStatus,
  head_tree: Option<&[HeadTreeEntry]>,
  limits: &SnapshotLimits,
) -> Result<SnapshotManifest, SnapshotError> {
  if status.entries.len() > limits.max_entries {
    return Err(limit_error(
      "max_entries",
      format!(
        "{} paths changed, cap is {}",
        status.entries.len(),
        limits.max_entries
      ),
    ));
  }
  let baseline_entries = head_tree.map_or(0, <[_]>::len);
  if baseline_entries > limits.max_baseline_entries {
    return Err(limit_error(
      "max_baseline_entries",
      format!(
        "{baseline_entries} paths in HEAD's tree, cap is {}",
        limits.max_baseline_entries
      ),
    ));
  }
  let blobs_dir = staging_dir.join(BLOBS_DIR);
  crate::platform::perms::create_dir_all_private(&blobs_dir)
    .map_err(|error| io_error(&blobs_dir, error))?;
  tighten_private(&blobs_dir)?;
  let mut total_bytes: u64 = 0;
  let mut seen = HashSet::with_capacity(status.entries.len());
  let delta_rows = status
    .entries
    .chunk_by(|a, b| a.path() == b.path())
    .filter_map(<[_]>::last)
    .map(|entry| {
      seen.insert(entry.path());
      Source::Delta(entry)
    });
  let (captured, excluded) = capture_layer(
    worktree_root,
    &blobs_dir,
    delta_rows,
    limits,
    &mut total_bytes,
  )?;
  let baseline = if let Some(head_tree) = head_tree {
    let uncovered = head_tree
      .iter()
      .filter(|entry| !seen.contains(entry.path.as_str()))
      .map(Source::Head);
    let (entries, excluded) = capture_layer(
      worktree_root,
      &blobs_dir,
      uncovered,
      limits,
      &mut total_bytes,
    )?;
    Some(Baseline::HeadTree { entries, excluded })
  } else {
    status.head_commit.as_ref().map(|_| Baseline::External)
  };
  Ok(SnapshotManifest {
    version: MANIFEST_VERSION,
    head_commit: status.head_commit,
    baseline,
    captured,
    excluded,
  })
}

pub(crate) fn file_digest(
  path: &Path,
  buffer_size: usize,
) -> std::io::Result<sha2::digest::Output<Sha256>> {
  use std::io::Read as _;
  let mut file = std::fs::File::open(path)?;
  let mut hasher = Sha256::new();
  let mut buffer = vec![0u8; buffer_size];
  loop {
    let read = file.read(&mut buffer)?;
    if read == 0 {
      return Ok(hasher.finalize());
    }
    hasher.update(&buffer[..read]);
  }
}

pub(crate) fn git_blob_oid(content: &[u8], sha256: bool) -> String {
  let header = format!("blob {}\0", content.len());
  let digest = if sha256 {
    let mut hasher = Sha256::new();
    hasher.update(header.as_bytes());
    hasher.update(content);
    format!("{:x}", hasher.finalize())
  } else {
    let mut hasher = Sha1::new();
    hasher.update(header.as_bytes());
    hasher.update(content);
    format!("{:x}", hasher.finalize())
  };
  digest
}

#[derive(Clone, Copy)]
enum Source<'a> {
  Delta(&'a StatusEntry),
  Head(&'a HeadTreeEntry),
}

#[derive(Debug)]
enum LeafOutcome {
  Entry(CapturedEntry),
  Excluded(ExcludedEntry),
  Missing,
}

fn capture_layer<'a>(
  worktree_root: &Path,
  blobs_dir: &Path,
  sources: impl Iterator<Item = Source<'a>>,
  limits: &SnapshotLimits,
  total_bytes: &mut u64,
) -> Result<(Vec<CapturedEntry>, Vec<ExcludedEntry>), SnapshotError> {
  let mut entries = Vec::new();
  let mut excluded = Vec::new();
  for source in sources {
    match capture_leaf(worktree_root, blobs_dir, source, limits, total_bytes)? {
      LeafOutcome::Entry(entry) => entries.push(entry),
      LeafOutcome::Excluded(entry) => excluded.push(entry),
      LeafOutcome::Missing => {}
    }
  }
  Ok((entries, excluded))
}

enum OpenLeaf {
  File { content: Vec<u8>, executable: bool },
  Symlink { target: String },
  AncestorSymlink,
  Missing,
  NotRegularFile,
}

struct FdGuard(nix::libc::c_int);

impl Drop for FdGuard {
  fn drop(&mut self) {
    let _ = nix::unistd::close(self.0);
  }
}

fn open_leaf(
  root: &Path,
  path: &str,
  max_bytes: usize,
  classify_only: bool,
) -> std::io::Result<OpenLeaf> {
  use nix::fcntl::{openat, AtFlags, OFlag};
  use nix::sys::stat::{fstat, fstatat, Mode, SFlag};
  let dir_flags = OFlag::O_RDONLY | OFlag::O_DIRECTORY | OFlag::O_NOFOLLOW | OFlag::O_CLOEXEC;
  let root = openat(None, root, dir_flags, Mode::empty()).map_err(io_from_errno)?;
  let mut dir = FdGuard(root);
  let mut components = path.split('/').filter(|component| !component.is_empty());
  let Some(leaf) = components.next_back() else {
    return Ok(OpenLeaf::Missing);
  };
  for component in components {
    let fd = match openat(Some(dir.0), component, dir_flags, Mode::empty()) {
      Ok(fd) => FdGuard(fd),
      Err(nix::errno::Errno::ELOOP) => return Ok(OpenLeaf::AncestorSymlink),
      Err(nix::errno::Errno::ENOTDIR) => {
        let stat =
          fstatat(Some(dir.0), component, AtFlags::AT_SYMLINK_NOFOLLOW).map_err(io_from_errno)?;
        return Ok(
          if stat.st_mode & SFlag::S_IFMT.bits() == SFlag::S_IFLNK.bits() {
            OpenLeaf::AncestorSymlink
          } else {
            OpenLeaf::Missing
          },
        );
      }
      Err(nix::errno::Errno::ENOENT) => return Ok(OpenLeaf::Missing),
      Err(errno) => return Err(io_from_errno(errno)),
    };
    dir = fd;
  }
  match openat(
    Some(dir.0),
    leaf,
    OFlag::O_RDONLY | OFlag::O_NOFOLLOW | OFlag::O_NONBLOCK | OFlag::O_CLOEXEC,
    Mode::empty(),
  ) {
    Ok(fd) => {
      let fd = FdGuard(fd);
      let metadata = fstat(fd.0).map_err(io_from_errno)?;
      let mode = nix::sys::stat::SFlag::from_bits_truncate(metadata.st_mode);
      if mode.contains(nix::sys::stat::SFlag::S_IFREG) {
        let mut content = Vec::new();
        if !classify_only {
          let mut buffer = vec![0u8; 128 * 1024];
          while content.len() <= max_bytes {
            let read = nix::unistd::read(fd.0, &mut buffer).map_err(io_from_errno)?;
            if read == 0 {
              break;
            }
            content.extend_from_slice(&buffer[..read]);
          }
        }
        return Ok(OpenLeaf::File {
          content,
          executable: metadata.st_mode & 0o111 != 0,
        });
      }
      Ok(OpenLeaf::NotRegularFile)
    }
    Err(nix::errno::Errno::ELOOP) => {
      let target = nix::fcntl::readlinkat(Some(dir.0), leaf).map_err(io_from_errno)?;
      let Ok(target) = target.into_string() else {
        return Err(::core::convert::Into::into({
          std::io::Error::new(std::io::ErrorKind::InvalidData, "non-UTF-8 link target")
        }));
      };
      Ok(OpenLeaf::Symlink { target })
    }
    Err(nix::errno::Errno::ENOENT) => Ok(OpenLeaf::Missing),
    Err(nix::errno::Errno::ENXIO | nix::errno::Errno::EOPNOTSUPP) => Ok(OpenLeaf::NotRegularFile),
    Err(errno) => Err(io_from_errno(errno)),
  }
}

fn io_from_errno(errno: nix::errno::Errno) -> std::io::Error {
  std::io::Error::from_raw_os_error(errno as i32)
}

fn capture_leaf(
  worktree_root: &Path,
  blobs_dir: &Path,
  source: Source<'_>,
  limits: &SnapshotLimits,
  total_bytes: &mut u64,
) -> Result<LeafOutcome, SnapshotError> {
  let (path, status, gitlink, expected) = match source {
    Source::Delta(StatusEntry::Tracked { path, xy, gitlink }) => {
      (path, xy.as_str(), *gitlink, None)
    }
    Source::Delta(StatusEntry::Untracked { path }) => (path, "??", false, None),
    Source::Head(entry) => (&entry.path, entry.mode.as_str(), false, Some(entry)),
  };
  let exclude = |reason| {
    Ok(LeafOutcome::Excluded(ExcludedEntry {
      path: path.clone(),
      reason,
    }))
  };
  if expected.is_none() && !is_safe_relative_path(path) {
    return Err(SnapshotError::MalformedStatus {
      detail: format!("unsafe path {path:?}"),
    });
  }
  if expected.is_some_and(|entry| entry.gitlink) {
    return exclude(ExcludeReason::Submodule);
  }
  if is_secret_path(path) {
    return exclude(ExcludeReason::Secret);
  }
  if matches!(source, Source::Delta(StatusEntry::Untracked { .. })) && path.ends_with('/') {
    return exclude(ExcludeReason::NestedRepository);
  }
  let cap = usize::try_from(limits.max_file_bytes).unwrap_or(usize::MAX);
  let leaf = open_leaf(worktree_root, path, cap, gitlink)
    .map_err(|error| io_error(&worktree_root.join(path), error))?;
  match leaf {
    OpenLeaf::AncestorSymlink => exclude(ExcludeReason::SymlinkedAncestor),
    OpenLeaf::Missing => match source {
      Source::Delta(StatusEntry::Untracked { .. }) => Ok(LeafOutcome::Missing),
      Source::Delta(StatusEntry::Tracked { .. }) => {
        Ok(LeafOutcome::Entry(CapturedEntry::Deleted {
          path: path.clone(),
          status: status.to_string(),
        }))
      }
      Source::Head(entry) if entry.skip_worktree => exclude(ExcludeReason::SkipWorktree),
      Source::Head(_) => Err(SnapshotError::ConcurrentMutation {
        detail: format!("{path:?} vanished from the worktree during capture"),
      }),
    },
    OpenLeaf::NotRegularFile | OpenLeaf::Symlink { .. } | OpenLeaf::File { .. } if gitlink => {
      exclude(ExcludeReason::Submodule)
    }
    OpenLeaf::NotRegularFile => exclude(ExcludeReason::NotRegularFile),
    OpenLeaf::Symlink { target } => {
      if symlink_target_stays_inside(path, &target) {
        if let Some(expected) = expected {
          verify_against_head(expected, "120000", target.as_bytes())?;
        }
        Ok(LeafOutcome::Entry(CapturedEntry::Symlink {
          path: path.clone(),
          status: status.to_string(),
          target,
        }))
      } else {
        exclude(ExcludeReason::EscapingSymlink)
      }
    }
    OpenLeaf::File {
      content,
      mut executable,
    } => {
      if content.len() as u64 > limits.max_file_bytes {
        return Err(limit_error(
          "max_file_bytes",
          format!(
            "{path} is {} bytes, cap is {}",
            content.len(),
            limits.max_file_bytes
          ),
        ));
      }
      *total_bytes += content.len() as u64;
      if *total_bytes > limits.max_total_bytes {
        return Err(limit_error(
          "max_total_bytes",
          format!(
            "{total_bytes} bytes of captured content, cap is {}",
            limits.max_total_bytes
          ),
        ));
      }
      if let Some(expected) = expected {
        executable = expected.mode == "100755";
        let mode = if executable { "100755" } else { "100644" };
        verify_against_head(expected, mode, &content)?;
      }
      let sha256 = format!("{:x}", Sha256::digest(&content));
      let blob = blobs_dir.join(&sha256);
      if std::fs::symlink_metadata(&blob).is_err() {
        std::fs::write(&blob, &content).map_err(|error| io_error(&blob, error))?;
        tighten_private_file(&blob)?;
      }
      Ok(LeafOutcome::Entry(CapturedEntry::File {
        path: path.clone(),
        status: status.to_string(),
        sha256,
        bytes: content.len() as u64,
        executable,
      }))
    }
  }
}

fn verify_against_head(
  expected: &HeadTreeEntry,
  mode: &str,
  content: &[u8],
) -> Result<(), SnapshotError> {
  let path = &expected.path;
  let oid = git_blob_oid(content, expected.oid.len() == SHA256_OID_HEX_LEN);
  if expected.oid != oid {
    return Err(SnapshotError::ConcurrentMutation {
      detail: format!(
        "{path} hashes to object {oid} but HEAD records {}",
        expected.oid
      ),
    });
  }
  if expected.mode != mode {
    return Err(SnapshotError::ConcurrentMutation {
      detail: format!("{path} is mode {mode} but HEAD records {}", expected.mode),
    });
  }
  Ok(())
}

fn tighten_private(dir: &Path) -> Result<(), SnapshotError> {
  crate::platform::perms::restrict_dir(dir).map_err(|error| io_error(dir, error))
}

fn tighten_private_file(path: &Path) -> Result<(), SnapshotError> {
  crate::platform::perms::restrict_file(path).map_err(|error| io_error(path, error))
}

fn limit_error(limit: &str, detail: String) -> SnapshotError {
  SnapshotError::Limit {
    limit: limit.to_string(),
    detail,
  }
}

fn io_error(path: &Path, error: std::io::Error) -> SnapshotError {
  SnapshotError::Io {
    path: path.to_path_buf(),
    source: error,
  }
}

fn write_manifest(
  staging_dir: &Path,
  manifest: &SnapshotManifest,
) -> Result<PathBuf, SnapshotError> {
  let manifest_path = staging_dir.join(MANIFEST_FILE);
  let bytes = serde_json::to_vec(manifest).map_err(|error| SnapshotError::Manifest {
    path: manifest_path.clone(),
    detail: format!("serialization failed: {error}"),
  })?;
  if bytes.len() as u64 > verify::MAX_MANIFEST_BYTES {
    return Err(limit_error(
      "max_manifest_bytes",
      format!(
        "manifest is {} bytes, cap is {}",
        bytes.len(),
        verify::MAX_MANIFEST_BYTES
      ),
    ));
  }
  let temp_path = staging_dir.join(format!("{MANIFEST_FILE}.tmp"));
  std::fs::write(&temp_path, &bytes).map_err(|error| io_error(&temp_path, error))?;
  std::fs::rename(&temp_path, &manifest_path).map_err(|error| io_error(&manifest_path, error))?;
  tighten_private_file(&manifest_path)?;
  Ok(manifest_path)
}

pub(crate) fn is_secret_path(path: &str) -> bool {
  const EXACT_NAMES: &[&str] = &[
    ".env",
    ".envrc",
    ".npmrc",
    ".netrc",
    ".git-credentials",
    "id_rsa",
    "id_dsa",
    "id_ecdsa",
    "id_ed25519",
  ];
  const SECRET_SUFFIXES: &[&str] = &[".pem", ".key", ".p12", ".pfx"];
  let name = path.rsplit_once('/').map_or(path, |(_, name)| name);
  EXACT_NAMES.contains(&name)
    || name.starts_with(".env.")
    || SECRET_SUFFIXES.iter().any(|suffix| name.ends_with(suffix))
}
