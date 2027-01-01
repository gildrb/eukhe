use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::fs;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Stdio;

use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, BufReader};

use super::MAX_WORKSPACE_FILES;
use crate::storage::workspace_snapshot::git::git_command;

pub(super) const STAGED_SUFFIX: &str = ".eukhe-handback";

fn optional<T>(
  result: io::Result<T>,
  absent: impl Fn(&io::Error) -> bool,
) -> io::Result<Option<T>> {
  match result {
    Err(error) if absent(&error) => Ok(None),
    other => other.map(Some),
  }
}

pub(super) fn if_present<T>(result: io::Result<T>) -> io::Result<Option<T>> {
  eukhe_platform::fs::missing(result)
}

pub(super) fn listed<T>(result: io::Result<T>) -> io::Result<Option<T>> {
  optional(result, gone)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Content {
  File { digest: [u8; 32], executable: bool },
  Link(PathBuf),
}

pub(super) fn content(path: &Path) -> io::Result<Option<Content>> {
  let Some(meta) = listed(fs::symlink_metadata(path))? else {
    return Ok(None);
  };
  if meta.file_type().is_symlink() {
    return Ok(Some(Content::Link(fs::read_link(path)?)));
  }
  if !meta.is_file() {
    return Ok(None);
  }
  Ok(Some(Content::File {
    digest: crate::storage::workspace_snapshot::file_digest(path, 64 * 1024)?.into(),
    executable: meta.permissions().mode() & 0o111 != 0,
  }))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Copied {
  Cloned,
  Plain,
  Skipped,
}

pub(super) fn copy_entry(from: &Path, to: &Path) -> io::Result<Copied> {
  let Some(meta) = listed(fs::symlink_metadata(from))? else {
    return Ok(Copied::Skipped);
  };
  if let Some(dir) = to.parent() {
    fs::create_dir_all(dir)?;
  }
  if meta.file_type().is_symlink() {
    let Some(target) = listed(fs::read_link(from))? else {
      return Ok(Copied::Skipped);
    };
    std::os::unix::fs::symlink(target, to)?;
    return Ok(Copied::Cloned);
  }
  if !meta.is_file() {
    return Ok(Copied::Skipped);
  }
  if clone_file(from, to, &meta).is_ok() {
    return Ok(Copied::Cloned);
  }
  Ok(listed(fs::copy(from, to))?.map_or(Copied::Skipped, |_| Copied::Plain))
}

fn gone(error: &io::Error) -> bool {
  matches!(
    error.kind(),
    io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
  )
}

#[cfg(target_os = "linux")]
pub(crate) fn clone_file(from: &Path, to: &Path, meta: &fs::Metadata) -> io::Result<()> {
  let source = fs::File::open(from)?;
  let target = fs::OpenOptions::new()
    .write(true)
    .create_new(true)
    .open(to)?;
  let cloned = rustix::fs::ioctl_ficlone(&target, &source)
    .map_err(io::Error::from)
    .and_then(|()| target.set_permissions(meta.permissions()));
  if cloned.is_err() {
    drop(target);
    fs::remove_file(to)?;
  }
  cloned
}

fn destination(to: &Path) -> io::Result<(&Path, &OsStr)> {
  to.parent().zip(to.file_name()).ok_or_else(|| {
    io::Error::new(
      io::ErrorKind::InvalidInput,
      format!("no directory and name in {}", to.display()),
    )
  })
}

#[cfg(target_os = "macos")]
pub(crate) fn clone_file(from: &Path, to: &Path, _meta: &fs::Metadata) -> io::Result<()> {
  let (dir, name) = destination(to)?;
  let source = fs::File::open(from)?;
  let dir = fs::File::open(dir)?;
  rustix::fs::fclonefileat(&source, &dir, name, rustix::fs::CloneFlags::empty())
    .map_err(io::Error::from)
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
pub(crate) fn clone_file(_from: &Path, _to: &Path, _meta: &fs::Metadata) -> io::Result<()> {
  Err(io::Error::new(
    io::ErrorKind::Unsupported,
    "no extent clone on this platform",
  ))
}

pub(super) fn replace(from: &Path, to: &Path) -> io::Result<()> {
  let (dir, name) = destination(to)?;
  let mut staged_name = OsStr::new(".").to_os_string();
  staged_name.push(name);
  staged_name.push(STAGED_SUFFIX);
  let staged = dir.join(staged_name);
  if if_present(fs::symlink_metadata(&staged))?.is_some() {
    fs::remove_file(&staged)?;
  }
  match copy_entry(from, &staged)? {
    Copied::Cloned | Copied::Plain => {
      if !fs::symlink_metadata(&staged)?.file_type().is_symlink() {
        fs::File::open(&staged)?.sync_all()?;
      }
      fs::rename(&staged, to)
    }
    Copied::Skipped => Err(io::Error::new(
      io::ErrorKind::NotFound,
      format!(
        "source {} vanished before it could be copied",
        from.display()
      ),
    )),
  }
}

pub(super) fn remove(to: &Path) -> io::Result<()> {
  if let Some(meta) = if_present(fs::symlink_metadata(to))? {
    if meta.is_dir() {
      return Err(io::Error::new(
        io::ErrorKind::IsADirectory,
        format!("{} is a directory", to.display()),
      ));
    }
    fs::remove_file(to)?;
  }
  Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Listing {
  All,
  NotIgnored,
}

const MAX_PATH_BYTES: usize = 16 * 1024 * 1024;
const MAX_GIT_RECORD: u64 = 64 * 1024;

#[derive(Debug, thiserror::Error)]
#[error("workspace exceeds {MAX_WORKSPACE_FILES} files or {MAX_PATH_BYTES} bytes of file names; narrow the workspace or assign paths inside smaller repositories")]
struct CopyLimit;

#[derive(Default)]
struct Paths {
  names: BTreeSet<PathBuf>,
  bytes: usize,
}

impl Paths {
  fn insert(&mut self, path: PathBuf) -> io::Result<()> {
    let bytes = path.as_os_str().len();
    if self.names.insert(path) {
      self.bytes += bytes;
      if self.names.len() > MAX_WORKSPACE_FILES || self.bytes > MAX_PATH_BYTES {
        return Err(io::Error::other(CopyLimit));
      }
    }
    Ok(())
  }
}

pub(super) fn walk(
  dir: &Path,
  listing: Listing,
  left_out: Vec<PathBuf>,
) -> io::Result<BTreeSet<PathBuf>> {
  collect_paths(walked(dir, listing, left_out))
}

fn collect_paths(
  entries: impl Iterator<Item = io::Result<PathBuf>>,
) -> io::Result<BTreeSet<PathBuf>> {
  let mut paths = Paths::default();
  for path in entries {
    paths.insert(path?)?;
  }
  Ok(paths.names)
}

pub(super) fn walked(
  dir: &Path,
  listing: Listing,
  left_out: Vec<PathBuf>,
) -> impl Iterator<Item = io::Result<PathBuf>> + '_ {
  walk_under(dir, listing, left_out, BTreeSet::new())
}

fn walk_under(
  dir: &Path,
  listing: Listing,
  left_out: Vec<PathBuf>,
  projects: BTreeSet<PathBuf>,
) -> impl Iterator<Item = io::Result<PathBuf>> + '_ {
  let mut builder = ignore::WalkBuilder::new(dir);
  builder.standard_filters(false).follow_links(false);
  match listing {
    Listing::All => {}
    Listing::NotIgnored => {
      builder.git_ignore(true).require_git(false);
    }
  }
  let root = dir.to_path_buf();
  builder.filter_entry(move |entry| {
    !matches!(entry.file_name().to_str(), Some(".git" | ".jj"))
      && entry.path().strip_prefix(&root).is_ok_and(|relative| {
        !left_out.iter().any(|out| relative == out)
          && (projects.is_empty()
            || projects
              .iter()
              .any(|project| relative.starts_with(project) || project.starts_with(relative)))
      })
  });
  builder.build().filter_map(move |entry| match entry {
    Err(error) if error.io_error().is_some_and(gone) && fs::symlink_metadata(dir).is_ok() => None,
    Err(error) => Some(Err(io::Error::other(error))),
    Ok(entry) => entry
      .file_type()
      .filter(|kind| kind.is_file() || kind.is_symlink())
      .and_then(|_| entry.path().strip_prefix(dir).ok())
      .map(|relative| Ok(relative.to_path_buf())),
  })
}

fn project_root(dir: &Path, unit: &Path, left_out: &[PathBuf]) -> io::Result<PathBuf> {
  if unit.as_os_str().is_empty()
    || unit.components().any(
      |part| !matches!(part, std::path::Component::Normal(name) if name != ".git" && name != ".jj"),
    )
    || left_out.iter().any(|out| unit.starts_with(out))
  {
    return Err(io::Error::other(CopyLimit));
  }
  let mut root = PathBuf::new();
  for part in unit {
    root.push(part);
    let path = dir.join(&root);
    if !if_present(fs::symlink_metadata(&path))?.is_some_and(|meta| meta.is_dir()) {
      break;
    }
    for marker in [".git", ".jj"] {
      if if_present(fs::symlink_metadata(path.join(marker)))?
        .is_some_and(|meta| meta.is_dir() || (marker == ".git" && meta.is_file()))
      {
        return Ok(root);
      }
    }
  }
  Err(io::Error::other(CopyLimit))
}

#[tracing::instrument(level = "debug", skip(scope))]
pub(super) async fn parent_paths(
  dir: &Path,
  left_out: Vec<PathBuf>,
  scope: &[String],
) -> anyhow::Result<BTreeSet<PathBuf>> {
  if let Some(paths) = git_paths(dir, &left_out).await? {
    return Ok(paths);
  }
  let dir = dir.to_path_buf();
  let excluded = left_out.clone();
  let parent = dir.clone();
  match tokio::task::spawn_blocking(move || walk(&parent, Listing::NotIgnored, excluded)).await? {
    Err(error)
      if !scope.is_empty() && matches!(error.get_ref(), Some(cause) if cause.is::<CopyLimit>()) => {
    }
    result => return Ok(result?),
  }
  let scope = scope.to_vec();
  Ok(
    tokio::task::spawn_blocking(move || {
      let projects = scope
        .iter()
        .map(|unit| project_root(&dir, Path::new(unit), &left_out))
        .collect::<io::Result<BTreeSet<_>>>()?;
      collect_paths(walk_under(&dir, Listing::NotIgnored, left_out, projects))
    })
    .await??,
  )
}

pub(super) async fn git_paths(
  dir: &Path,
  left_out: &[PathBuf],
) -> io::Result<Option<BTreeSet<PathBuf>>> {
  let child = git_command(
    &[
      "ls-files",
      "-z",
      "--cached",
      "--others",
      "--exclude-standard",
    ],
    dir,
  )
  .stdin(Stdio::null())
  .stdout(Stdio::piped())
  .stderr(Stdio::null())
  .kill_on_drop(true)
  .spawn();
  let mut child = match child {
    Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
    other => other?,
  };
  let stdout = child
    .stdout
    .take()
    .ok_or_else(|| io::Error::other("missing git ls-files pipe"))?;
  let paths = read_git_paths(stdout, left_out).await?;
  Ok(child.wait().await?.success().then_some(paths))
}

async fn read_git_paths(
  stdout: impl AsyncRead + Unpin,
  left_out: &[PathBuf],
) -> io::Result<BTreeSet<PathBuf>> {
  let mut reader = BufReader::new(stdout);
  let mut record = Vec::new();
  let mut paths = Paths::default();
  while (&mut reader)
    .take(MAX_GIT_RECORD)
    .read_until(0, &mut record)
    .await?
    != 0
  {
    if record.pop() != Some(0) {
      return Err(io::Error::new(
        io::ErrorKind::InvalidData,
        format!(
          "git ls-files returned an unterminated path or one exceeding {MAX_GIT_RECORD} bytes"
        ),
      ));
    }
    let path = Path::new(OsStr::from_bytes(&record));
    if !record.is_empty() && !left_out.iter().any(|out| path.starts_with(out)) {
      paths.insert(path.to_path_buf())?;
    }
    record.clear();
  }
  Ok(paths.names)
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn a_scoped_copy_requires_unambiguous_relative_project_roots() -> io::Result<()> {
    let parent = tempfile::tempdir()?;
    let dir = parent.path();
    fs::create_dir_all(dir.join("repo/.jj"))?;
    fs::create_dir_all(dir.join("repo/state/.git"))?;
    std::os::unix::fs::symlink(dir.join("repo"), dir.join("link"))?;
    let excluded = [PathBuf::from("repo/state")];
    for unit in [
      "",
      ".",
      "/repo",
      "repo/../elsewhere",
      "repo/.jj",
      "repo/state/a",
      "link/file",
      "missing",
    ] {
      assert!(
        project_root(dir, Path::new(unit), &excluded).is_err(),
        "{unit:?}"
      );
    }
    assert_eq!(
      project_root(dir, Path::new("repo/new/file"), &excluded)?,
      Path::new("repo")
    );
    Ok(())
  }

  #[tokio::test]
  async fn git_rejects_an_oversized_or_partial_record() {
    let long = vec![b'x'; MAX_GIT_RECORD.try_into().unwrap()];
    for data in [long.as_slice(), b"ok\0partial"] {
      assert_eq!(
        read_git_paths(data, &[]).await.unwrap_err().kind(),
        io::ErrorKind::InvalidData
      );
    }
  }

  #[tokio::test]
  async fn git_excludes_state_and_deduplicates_before_counting_files() {
    use std::io::Write;
    let mut listing = b"state/hidden\0a\0a\0".to_vec();
    for n in 1..MAX_WORKSPACE_FILES {
      write!(listing, "{n}\0").unwrap();
    }
    let excluded = [PathBuf::from("state")];
    assert_eq!(
      read_git_paths(listing.as_slice(), &excluded)
        .await
        .unwrap()
        .len(),
      MAX_WORKSPACE_FILES
    );
    listing.extend_from_slice(b"overflow\0");
    assert!(read_git_paths(listing.as_slice(), &excluded).await.is_err());
  }

  #[test]
  fn workspace_path_bytes_are_bounded_independently_of_count() {
    let mut paths = Paths {
      bytes: MAX_PATH_BYTES - 1,
      ..Paths::default()
    };
    paths.insert("a".into()).unwrap();
    paths.insert("a".into()).unwrap();
    assert!(paths.insert("b".into()).is_err());
  }
}
