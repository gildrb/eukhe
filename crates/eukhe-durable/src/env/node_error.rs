use std::io;
use std::sync::Arc;

use nix::errno::Errno;

use super::{FileError, FileErrorCode};

/// Classify the errno once for libuv's message and `toFileError`. Aborts
/// from the context are reported separately, not as OS errors.
#[allow(clippy::too_many_lines)]
fn uv_error(error: &io::Error) -> (&'static str, &'static str, FileErrorCode) {
  use FileErrorCode::{Invalid, IsDirectory, NotDirectory, NotFound, PermissionDenied, Unknown};

  const ERRORS: [(Errno, &str, &str, FileErrorCode); 37] = [
    (Errno::E2BIG, "E2BIG", "argument list too long", Unknown),
    (
      Errno::EACCES,
      "EACCES",
      "permission denied",
      PermissionDenied,
    ),
    (
      Errno::EAGAIN,
      "EAGAIN",
      "resource temporarily unavailable",
      Unknown,
    ),
    (Errno::EBADF, "EBADF", "bad file descriptor", Unknown),
    (Errno::EBUSY, "EBUSY", "resource busy or locked", Unknown),
    (Errno::ECANCELED, "ECANCELED", "operation canceled", Unknown),
    (Errno::EEXIST, "EEXIST", "file already exists", Unknown),
    (
      Errno::EFAULT,
      "EFAULT",
      "bad address in system call argument",
      Unknown,
    ),
    (Errno::EFBIG, "EFBIG", "file too large", Unknown),
    (Errno::EINTR, "EINTR", "interrupted system call", Unknown),
    (Errno::EINVAL, "EINVAL", "invalid argument", Invalid),
    (Errno::EIO, "EIO", "i/o error", Unknown),
    (
      Errno::EISDIR,
      "EISDIR",
      "illegal operation on a directory",
      IsDirectory,
    ),
    (
      Errno::ELOOP,
      "ELOOP",
      "too many symbolic links encountered",
      Unknown,
    ),
    (Errno::EMFILE, "EMFILE", "too many open files", Unknown),
    (Errno::EMLINK, "EMLINK", "too many links", Unknown),
    (
      Errno::ENAMETOOLONG,
      "ENAMETOOLONG",
      "name too long",
      Unknown,
    ),
    (Errno::ENFILE, "ENFILE", "file table overflow", Unknown),
    (Errno::ENODEV, "ENODEV", "no such device", Unknown),
    (
      Errno::ENOENT,
      "ENOENT",
      "no such file or directory",
      NotFound,
    ),
    (Errno::ENOEXEC, "ENOEXEC", "exec format error", Unknown),
    (Errno::ENOMEM, "ENOMEM", "not enough memory", Unknown),
    (Errno::ENOSPC, "ENOSPC", "no space left on device", Unknown),
    (Errno::ENOSYS, "ENOSYS", "function not implemented", Unknown),
    (Errno::ENOTDIR, "ENOTDIR", "not a directory", NotDirectory),
    (
      Errno::ENOTEMPTY,
      "ENOTEMPTY",
      "directory not empty",
      Unknown,
    ),
    (
      Errno::ENOTSUP,
      "ENOTSUP",
      "operation not supported on socket",
      Unknown,
    ),
    (Errno::ENXIO, "ENXIO", "no such device or address", Unknown),
    (
      Errno::EOVERFLOW,
      "EOVERFLOW",
      "value too large for defined data type",
      Unknown,
    ),
    (
      Errno::EPERM,
      "EPERM",
      "operation not permitted",
      PermissionDenied,
    ),
    (Errno::EPIPE, "EPIPE", "broken pipe", Unknown),
    (Errno::EROFS, "EROFS", "read-only file system", Unknown),
    (Errno::ESPIPE, "ESPIPE", "invalid seek", Unknown),
    (Errno::ESRCH, "ESRCH", "no such process", Unknown),
    (
      Errno::ETIMEDOUT,
      "ETIMEDOUT",
      "connection timed out",
      Unknown,
    ),
    (Errno::ETXTBSY, "ETXTBSY", "text file is busy", Unknown),
    (
      Errno::EXDEV,
      "EXDEV",
      "cross-device link not permitted",
      Unknown,
    ),
  ];

  error
    .raw_os_error()
    .map(Errno::from_raw)
    .and_then(|errno| {
      ERRORS
        .iter()
        .find(|(known, ..)| *known == errno)
        .map(|(_, name, description, code)| (*name, *description, *code))
    })
    .unwrap_or(("UNKNOWN", "unknown error", Unknown))
}

/// libuv's name and description of an OS error, as Node formats it
/// (`uv_err_name`, `uv_strerror`).
pub(crate) fn uv_error_name(error: &io::Error) -> (&'static str, &'static str) {
  let (name, description, _) = uv_error(error);
  (name, description)
}

/// The Node error code of an OS error, e.g. `"ENOENT"`.
pub(crate) fn uv_code(error: &io::Error) -> &'static str {
  uv_error(error).0
}

fn file_error(
  error: io::Error,
  operation: impl std::fmt::Display,
  path: Option<&str>,
) -> FileError {
  let (name, description, code) = uv_error(&error);
  let message = format!("{name}: {description}, {operation}");
  FileError::new(code, message, path.map(str::to_owned)).with_cause(Arc::new(error))
}

/// `toFileError` of the error Node throws when `syscall` on `path` fails:
/// message `CODE: description, syscall 'path'`, `error.path` = `path`.
pub(crate) fn fs_error(error: io::Error, syscall: &str, path: &str) -> FileError {
  file_error(error, format_args!("{syscall} '{path}'"), Some(path))
}

/// [`fs_error`] of a two-path call: message `CODE: description, syscall
/// 'path' -> 'dest'`, `error.path` = `path`.
pub(crate) fn fs_error_dest(error: io::Error, syscall: &str, path: &str, dest: &str) -> FileError {
  file_error(
    error,
    format_args!("{syscall} '{path}' -> '{dest}'"),
    Some(path),
  )
}

/// `toFileError(error, fallbackPath)` of a failed call on an open file
/// descriptor (`read`, `fstat`, `fsync`, ...), whose Node message names no
/// path: `CODE: description, syscall`.
pub(crate) fn fd_error(error: io::Error, syscall: &str, fallback_path: Option<&str>) -> FileError {
  file_error(error, syscall, fallback_path)
}
