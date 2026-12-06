//! Sync primitives matched to each file's durability class: plain `fsync`
//! for append-only rows, and the directory sync a durable rename needs.

use std::fs::File;
use std::io;
use std::os::fd::AsRawFd;
use std::path::Path;

/// fsync a directory so a completed rename inside it survives a crash.
///
/// # Errors
///
/// Returns an error when the directory cannot be opened or synced.
pub fn sync_directory(path: &Path) -> io::Result<()> {
    File::open(path)?.sync_all()
}

/// Flush one file's written bytes with a plain `fsync(2)`; std's
/// `sync_data`/`sync_all` take the `F_FULLFSYNC` barrier on Apple, which
/// costs a drive-cache flush per append row.
///
/// # Errors
///
/// Returns the OS error when the sync fails.
pub fn fsync(file: &File) -> io::Result<()> {
    nix::unistd::fsync(file.as_raw_fd()).map_err(io::Error::from)
}

/// Rename `from` to `to` only when nothing is at `to`: the check and the
/// rename are one step of the kernel (`renameat2` `RENAME_NOREPLACE` on
/// Linux, `renameatx_np` `RENAME_EXCL` on macOS), so a rename never
/// replaces an entry, even an empty directory that appeared meanwhile.
///
/// # Errors
///
/// `AlreadyExists` when an entry is at `to`; else the OS error (also on a
/// file system that cannot rename without replacement).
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

/// The stat identity of one file: dev/ino/mtime/len. Content rewrites
/// change the mtime or the inode, so a match means the content is unchanged.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FileIdentity {
    pub dev: u64,
    pub ino: u64,
    pub mtime_sec: i64,
    pub mtime_nsec: i64,
    pub len: u64,
}

/// Read [`FileIdentity`] off a file's metadata.
#[must_use]
pub fn stat_identity(metadata: &std::fs::Metadata) -> FileIdentity {
    use std::os::unix::fs::MetadataExt;
    FileIdentity {
        dev: metadata.dev(),
        ino: metadata.ino(),
        mtime_sec: metadata.mtime(),
        mtime_nsec: metadata.mtime_nsec(),
        len: metadata.len(),
    }
}
