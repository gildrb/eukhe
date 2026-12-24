use std::fs::File;
use std::io;
use std::os::fd::AsRawFd;
use std::path::Path;

/// # Errors
pub fn sync_directory(path: &Path) -> io::Result<()> {
  File::open(path)?.sync_all()
}

/// # Errors
pub fn fsync(file: &File) -> io::Result<()> {
  nix::unistd::fsync(file.as_raw_fd()).map_err(io::Error::from)
}

/// # Errors
pub fn rename_no_replace(from: &Path, to: &Path) -> io::Result<()> {
  rustix::fs::renameat_with(
    rustix::fs::CWD,
    from,
    rustix::fs::CWD,
    to,
    rustix::fs::RenameFlags::NOREPLACE,
  )
  .map_err(io::Error::from)
}
