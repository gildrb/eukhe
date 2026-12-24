use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::fs;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use crate::workspace_snapshot::git::git_command;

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
  optional(result, |error| error.kind() == io::ErrorKind::NotFound)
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
    digest: crate::workspace_snapshot::file_digest(path, 64 * 1024)?.into(),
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
fn clone_file(from: &Path, to: &Path, meta: &fs::Metadata) -> io::Result<()> {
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
fn clone_file(from: &Path, to: &Path, _meta: &fs::Metadata) -> io::Result<()> {
  let (dir, name) = destination(to)?;
  let source = fs::File::open(from)?;
  let dir = fs::File::open(dir)?;
  rustix::fs::fclonefileat(&source, &dir, name, rustix::fs::CloneFlags::empty())
    .map_err(io::Error::from)
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn clone_file(_from: &Path, _to: &Path, _meta: &fs::Metadata) -> io::Result<()> {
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

pub(super) fn walk(dir: &Path, listing: Listing) -> io::Result<BTreeSet<PathBuf>> {
  walked(dir, listing, Vec::new()).collect()
}

pub(super) fn walked(
  dir: &Path,
  listing: Listing,
  left_out: Vec<PathBuf>,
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
      && !entry
        .path()
        .strip_prefix(&root)
        .is_ok_and(|relative| left_out.iter().any(|out| relative == out.as_path()))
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

#[tracing::instrument(level = "debug")]
pub(super) async fn parent_paths(
  dir: &Path,
  left_out: Vec<PathBuf>,
) -> anyhow::Result<BTreeSet<PathBuf>> {
  if let Some(mut paths) = git_paths(dir).await {
    paths.retain(|path| !left_out.iter().any(|out| path.starts_with(out)));
    return Ok(paths);
  }
  let dir = dir.to_path_buf();
  Ok(
    tokio::task::spawn_blocking(move || {
      walked(&dir, Listing::NotIgnored, left_out).collect::<io::Result<_>>()
    })
    .await??,
  )
}

pub(super) async fn git_paths(dir: &Path) -> Option<BTreeSet<PathBuf>> {
  let output = git_command(
    &[
      "ls-files",
      "-z",
      "--cached",
      "--others",
      "--exclude-standard",
    ],
    dir,
  )
  .stdin(std::process::Stdio::null())
  .output()
  .await
  .ok()?;
  output.status.success().then(|| {
    output
      .stdout
      .split(|&b| b == 0)
      .filter(|path| !path.is_empty())
      .map(|path| PathBuf::from(OsStr::from_bytes(path)))
      .collect()
  })
}
