use std::fs::OpenOptions;
use std::path::Path;

use eukhe_types::platform::access::{PRIVATE_DIR_MODE, PRIVATE_FILE_MODE};

/// # Errors
pub fn restrict_file(path: &Path) -> std::io::Result<()> {
  use std::os::unix::fs::PermissionsExt;
  std::fs::set_permissions(path, std::fs::Permissions::from_mode(PRIVATE_FILE_MODE))
}

/// # Errors
pub fn restrict_dir(path: &Path) -> std::io::Result<()> {
  use std::os::unix::fs::PermissionsExt;
  std::fs::set_permissions(path, std::fs::Permissions::from_mode(PRIVATE_DIR_MODE))
}

pub fn set_private_mode(options: &mut OpenOptions) {
  use std::os::unix::fs::OpenOptionsExt;
  options.mode(PRIVATE_FILE_MODE);
}

#[must_use]
pub fn file_mode(path: &Path) -> Option<u32> {
  use std::os::unix::fs::PermissionsExt;
  std::fs::metadata(path)
    .ok()
    .map(|m| m.permissions().mode() & 0o777)
}

#[must_use]
pub fn is_executable(path: &Path) -> bool {
  use std::os::unix::fs::PermissionsExt;
  std::fs::metadata(path).is_ok_and(|m| m.permissions().mode() & 0o111 != 0)
}

#[must_use]
pub fn is_readable_writable(path: &Path) -> bool {
  nix::unistd::access(
    path,
    nix::unistd::AccessFlags::R_OK | nix::unistd::AccessFlags::W_OK,
  )
  .is_ok()
}

/// # Errors
pub fn restrict_open_file(file: &std::fs::File) -> std::io::Result<()> {
  use std::os::unix::fs::PermissionsExt;
  file.set_permissions(std::fs::Permissions::from_mode(PRIVATE_FILE_MODE))
}

/// # Errors
pub fn create_dir_all_private(path: &Path) -> std::io::Result<()> {
  use std::os::unix::fs::DirBuilderExt;
  std::fs::DirBuilder::new()
    .mode(PRIVATE_DIR_MODE)
    .recursive(true)
    .create(path)
}
