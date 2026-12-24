use std::ffi::OsString;
use std::fs;
use std::io;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use super::fs::{rename_no_replace, sync_directory};

/// # Errors
pub fn move_dir(from: &Path, to: &Path) -> io::Result<()> {
  let parent = to.parent().ok_or_else(|| {
    io::Error::new(
      io::ErrorKind::InvalidInput,
      format!("{} has no parent directory", to.display()),
    )
  })?;
  let lock = fs::File::open(parent)?;
  lock.lock()?;
  let (staging, mark) = (sibling(to, ".moving"), sibling(to, ".moved"));
  if exists(&mark)? && exists(to)? {
    return finish(from, &mark, parent);
  }
  remove(&staging)?;
  remove(&mark)?;
  if !not_found_as(fs::symlink_metadata(from).map(|meta| meta.is_dir()), false)? {
    return Ok(());
  }
  match rename_no_replace(from, to) {
    Ok(()) => {
      sync_directory(parent)?;
      return from.parent().map_or(Ok(()), sync_directory);
    }
    Err(error) if error.kind() == io::ErrorKind::CrossesDevices => {}
    Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
      return Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        format!(
          "{} and {} both hold a directory",
          from.display(),
          to.display()
        ),
      ));
    }
    Err(error) => return Err(error),
  }
  copy_tree(from, &staging)?;
  fs::File::create(&mark)?.sync_all()?;
  sync_directory(parent)?;
  rename_no_replace(&staging, to)?;
  sync_directory(parent)?;
  finish(from, &mark, parent)
}

fn finish(from: &Path, mark: &Path, parent: &Path) -> io::Result<()> {
  remove(from)?;
  if let Some(dir) = from.parent() {
    not_found_as(sync_directory(dir), ())?;
  }
  remove(mark)?;
  sync_directory(parent)
}

fn not_found_as<T>(result: io::Result<T>, absent: T) -> io::Result<T> {
  match result {
    Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(absent),
    outcome => outcome,
  }
}

fn sibling(path: &Path, suffix: &str) -> PathBuf {
  let mut name = OsString::from(path.as_os_str());
  name.push(suffix);
  PathBuf::from(name)
}

fn exists(path: &Path) -> io::Result<bool> {
  not_found_as(fs::symlink_metadata(path).map(|_| true), false)
}

fn remove(path: &Path) -> io::Result<()> {
  let removed = match fs::symlink_metadata(path) {
    Ok(meta) if meta.is_dir() => fs::remove_dir_all(path),
    Ok(_) => fs::remove_file(path),
    Err(error) => Err(error),
  };
  not_found_as(removed, ())
}

fn copy_tree(from: &Path, to: &Path) -> io::Result<()> {
  let mut pending = vec![(from.to_path_buf(), to.to_path_buf())];
  let mut dirs = Vec::new();
  while let Some((source, target)) = pending.pop() {
    let meta = fs::symlink_metadata(&source)?;
    let kind = meta.file_type();
    if kind.is_symlink() {
      std::os::unix::fs::symlink(fs::read_link(&source)?, &target)?;
    } else if kind.is_dir() {
      fs::create_dir(&target)?;
      for entry in fs::read_dir(&source)? {
        let name = entry?.file_name();
        pending.push((source.join(&name), target.join(&name)));
      }
      dirs.push((target, meta.permissions().mode()));
    } else {
      fs::copy(&source, &target)?;
      fs::File::open(&target)?.sync_all()?;
    }
  }
  for (dir, mode) in dirs.into_iter().rev() {
    sync_directory(&dir)?;
    fs::set_permissions(&dir, fs::Permissions::from_mode(mode))?;
  }
  Ok(())
}

#[cfg(test)]
mod tests;
