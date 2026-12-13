//! Node-compatible failures of native file system calls: the messages and
//! codes `node:fs` puts on its errors, and `toFileError` of `env/node.ts`,
//! which maps them to [`FileError`] codes.

use std::io;
use std::sync::Arc;

use nix::errno::Errno;

use super::{FileError, FileErrorCode};

/// Classify the errno once for libuv's message and `toFileError`. Aborts
/// from the context are reported separately, not as OS errors.
fn uv_error(error: &io::Error) -> (&'static str, &'static str, FileErrorCode) {
    use FileErrorCode::{Invalid, IsDirectory, NotDirectory, NotFound, PermissionDenied, Unknown};

    match error.raw_os_error().map(Errno::from_raw) {
        Some(Errno::E2BIG) => ("E2BIG", "argument list too long", Unknown),
        Some(Errno::EACCES) => ("EACCES", "permission denied", PermissionDenied),
        Some(Errno::EAGAIN) => ("EAGAIN", "resource temporarily unavailable", Unknown),
        Some(Errno::EBADF) => ("EBADF", "bad file descriptor", Unknown),
        Some(Errno::EBUSY) => ("EBUSY", "resource busy or locked", Unknown),
        Some(Errno::ECANCELED) => ("ECANCELED", "operation canceled", Unknown),
        Some(Errno::EEXIST) => ("EEXIST", "file already exists", Unknown),
        Some(Errno::EFAULT) => ("EFAULT", "bad address in system call argument", Unknown),
        Some(Errno::EFBIG) => ("EFBIG", "file too large", Unknown),
        Some(Errno::EINTR) => ("EINTR", "interrupted system call", Unknown),
        Some(Errno::EINVAL) => ("EINVAL", "invalid argument", Invalid),
        Some(Errno::EIO) => ("EIO", "i/o error", Unknown),
        Some(Errno::EISDIR) => ("EISDIR", "illegal operation on a directory", IsDirectory),
        Some(Errno::ELOOP) => ("ELOOP", "too many symbolic links encountered", Unknown),
        Some(Errno::EMFILE) => ("EMFILE", "too many open files", Unknown),
        Some(Errno::EMLINK) => ("EMLINK", "too many links", Unknown),
        Some(Errno::ENAMETOOLONG) => ("ENAMETOOLONG", "name too long", Unknown),
        Some(Errno::ENFILE) => ("ENFILE", "file table overflow", Unknown),
        Some(Errno::ENODEV) => ("ENODEV", "no such device", Unknown),
        Some(Errno::ENOENT) => ("ENOENT", "no such file or directory", NotFound),
        Some(Errno::ENOEXEC) => ("ENOEXEC", "exec format error", Unknown),
        Some(Errno::ENOMEM) => ("ENOMEM", "not enough memory", Unknown),
        Some(Errno::ENOSPC) => ("ENOSPC", "no space left on device", Unknown),
        Some(Errno::ENOSYS) => ("ENOSYS", "function not implemented", Unknown),
        Some(Errno::ENOTDIR) => ("ENOTDIR", "not a directory", NotDirectory),
        Some(Errno::ENOTEMPTY) => ("ENOTEMPTY", "directory not empty", Unknown),
        Some(Errno::ENOTSUP) => ("ENOTSUP", "operation not supported on socket", Unknown),
        Some(Errno::ENXIO) => ("ENXIO", "no such device or address", Unknown),
        Some(Errno::EOVERFLOW) => (
            "EOVERFLOW",
            "value too large for defined data type",
            Unknown,
        ),
        Some(Errno::EPERM) => ("EPERM", "operation not permitted", PermissionDenied),
        Some(Errno::EPIPE) => ("EPIPE", "broken pipe", Unknown),
        Some(Errno::EROFS) => ("EROFS", "read-only file system", Unknown),
        Some(Errno::ESPIPE) => ("ESPIPE", "invalid seek", Unknown),
        Some(Errno::ESRCH) => ("ESRCH", "no such process", Unknown),
        Some(Errno::ETIMEDOUT) => ("ETIMEDOUT", "connection timed out", Unknown),
        Some(Errno::ETXTBSY) => ("ETXTBSY", "text file is busy", Unknown),
        Some(Errno::EXDEV) => ("EXDEV", "cross-device link not permitted", Unknown),
        Some(_) | None => ("UNKNOWN", "unknown error", Unknown),
    }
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
