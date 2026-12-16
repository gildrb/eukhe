//! The local execution environment: the host's file system and shell. Port
//! of `env/node.ts` (`NodeExecutionEnv`) for Linux and macOS.
//!
//! The Windows branches of `node.ts` (Git Bash discovery, `taskkill`) are not
//! ported: the port targets Linux and macOS only.

mod exec;
mod paths;
mod readers;
#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, HashSet};
use std::fs::{File, Metadata, OpenOptions};
use std::future::Future;
use std::io::{self, Read, Write};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
use std::sync::{Arc, Mutex};

use eukhe_chord::context::Context;
use futures::future::BoxFuture;
use nix::fcntl::OFlag;

use super::native_watch::{NativeFileWatcher, NativeWatchOptions};
use super::node_error::{fd_error, fs_error, fs_error_dest, uv_code};
use super::{
    BinaryReader, CreateDirOptions, DirReader, ExecCommand, ExecutionError, FileError,
    FileErrorCode, FileInfo, FileKind, FileSystem, FileWatcher, OnWatchChange,
    OpenBinaryReaderOptions, ReadTextLinesOptions, RemoveOptions, Shell, ShellExecOptions,
    ShellExecResult, TempFileOptions, TextLineReader, WatchTarget,
};
use readers::{NativeBinaryReader, NativeDirReader, NativeTextLineReader};

pub(crate) use paths::resolve_path;

/// The modes of the files and directories a [`NativeExecutionEnv`]
/// creates. A mode applies at creation only (no window); an existing file
/// keeps its own.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CreationModes {
    /// Node's modes (files 0o666, directories 0o777) less the process
    /// umask: the user's own files, which the tools write.
    #[default]
    Umask,
    /// Owner only (files 0o600, directories 0o700): eukhe's own state, a
    /// session storage.
    Private,
}

struct CreationModePair {
    file: u32,
    dir: u32,
}

impl CreationModes {
    fn modes(self) -> CreationModePair {
        match self {
            Self::Umask => CreationModePair {
                file: 0o666,
                dir: 0o777,
            },
            Self::Private => CreationModePair {
                file: eukhe_types::platform::access::PRIVATE_FILE_MODE,
                dir: eukhe_types::platform::access::PRIVATE_DIR_MODE,
            },
        }
    }
}

enum WriteMode {
    Replace,
    Append,
}

enum FlushTarget {
    File,
    Directory,
}

/// Options of [`NativeExecutionEnv::new`].
#[derive(Clone, Debug, Default)]
pub struct NativeExecutionEnvOptions {
    /// Directory relative paths and commands resolve against.
    pub cwd: String,
    /// The shell for string commands; default `/bin/bash`, else `bash` on
    /// `PATH`, else `sh`.
    pub shell_path: Option<String>,
    /// Variables commands get on top of the process environment.
    pub shell_env: Option<BTreeMap<String, String>>,
    pub watch: NativeWatchOptions,
    /// The modes of the files and directories `create_dir`, `write_file`
    /// and `append_file` create.
    pub creation: CreationModes,
}

/// The process's own file system and shell: the TS `NodeExecutionEnv`.
pub struct NativeExecutionEnv {
    cwd: String,
    shell_path: Option<String>,
    shell_env: Option<BTreeMap<String, String>>,
    watch_options: NativeWatchOptions,
    creation: CreationModes,
    /// Process groups of the commands still running.
    active_child_pids: Arc<Mutex<HashSet<u32>>>,
    #[cfg(test)]
    spill_hook: Option<exec::SpillHook>,
}

impl NativeExecutionEnv {
    /// Every local environment sees the same files.
    pub const ID: &'static str = "node:local";

    #[must_use]
    pub fn new(options: NativeExecutionEnvOptions) -> Self {
        Self {
            cwd: options.cwd,
            shell_path: options.shell_path,
            shell_env: options.shell_env,
            watch_options: options.watch,
            creation: options.creation,
            active_child_pids: Arc::new(Mutex::new(HashSet::new())),
            #[cfg(test)]
            spill_hook: None,
        }
    }

    fn resolve(&self, path: &str) -> String {
        resolve_path(&self.cwd, path)
    }

    /// Resolve and check cancellation on first poll, before any single-path I/O.
    fn at_path<'a, T, F>(
        &'a self,
        path: &'a str,
        cx: &'a Context,
        operation: impl FnOnce(String) -> F + Send + 'a,
    ) -> BoxFuture<'a, Result<T, FileError>>
    where
        F: Future<Output = Result<T, FileError>> + Send + 'a,
    {
        Box::pin(async move {
            let resolved = self.resolve(path);
            abort_result(cx, Some(&resolved))?;
            operation(resolved).await
        })
    }
}

/// `abortResult`: an `aborted` failure when the context is cancelled.
pub(super) fn abort_result(cx: &Context, path: Option<&str>) -> Result<(), FileError> {
    if cx.aborted() {
        return Err(FileError::new(
            FileErrorCode::Aborted,
            "aborted",
            path.map(str::to_owned),
        ));
    }
    Ok(())
}

/// The error Node's `fs` operations reject with when their signal aborts.
fn abort_error(path: &str) -> FileError {
    FileError::new(
        FileErrorCode::Aborted,
        "The operation was aborted",
        Some(path.to_owned()),
    )
}

/// Run blocking file system work on tokio's blocking pool.
pub(super) async fn blocking<T, F>(work: F) -> io::Result<T>
where
    F: FnOnce() -> io::Result<T> + Send + 'static,
    T: Send + 'static,
{
    tokio::task::spawn_blocking(work)
        .await
        .map_err(io::Error::other)?
}

/// Run blocking file system work on `path`, reporting `syscall` if it fails.
async fn blocking_fs<T, F>(path: &str, syscall: &str, work: F) -> Result<T, FileError>
where
    F: FnOnce(&str) -> io::Result<T> + Send + 'static,
    T: Send + 'static,
{
    let target = path.to_owned();
    blocking(move || work(&target))
        .await
        .map_err(|error| fs_error(error, syscall, path))
}

/// Whether a forced removal ignores a missing path.
fn ignored_missing(force: bool, error: &io::Error) -> bool {
    force && error.kind() == io::ErrorKind::NotFound
}

/// Keep the open and its dependent calls in one blocking job. Report the
/// failing syscall at the source, without wrapping and downcasting I/O errors.
async fn with_file<T: Send + 'static>(
    path: &str,
    options: OpenOptions,
    operation: impl FnOnce(File, &str) -> Result<T, FileError> + Send + 'static,
) -> Result<T, FileError> {
    let target = path.to_owned();
    tokio::task::spawn_blocking(move || {
        let file = options
            .open(&target)
            .map_err(|error| fs_error(error, "open", &target))?;
        operation(file, &target)
    })
    .await
    .map_err(|error| fs_error(io::Error::other(error), "open", path))?
}

/// Await `work` unless the context aborts first, like Node's `fs` calls that
/// take a `signal`.
async fn with_signal<T>(
    work: impl Future<Output = Result<T, FileError>>,
    cx: &Context,
    path: &str,
) -> Result<T, FileError> {
    match cx.abort_signal() {
        None => work.await,
        Some(signal) => tokio::select! {
            result = work => result,
            _ = signal.cancelled() => Err(abort_error(path)),
        },
    }
}

/// Node's `stats.mtimeMs`.
#[allow(
    clippy::cast_precision_loss,
    reason = "Node computes mtimeMs as a double the same way"
)]
pub(super) fn mtime_ms(metadata: &Metadata) -> f64 {
    metadata.mtime() as f64 * 1000.0 + metadata.mtime_nsec() as f64 / 1_000_000.0
}

/// `readdir(directory)`: entry names, sorted like libuv's `scandir` (byte
/// order). Names that are not UTF-8 are decoded lossily, as Node does.
pub(super) fn read_names(directory: &str) -> io::Result<Vec<String>> {
    let mut names = std::fs::read_dir(directory)?
        .map(|entry| entry.map(|entry| entry.file_name().to_string_lossy().into_owned()))
        .collect::<io::Result<Vec<_>>>()?;
    names.sort_unstable();
    Ok(names)
}

/// `fileInfoFromStats`.
pub(super) fn file_info_from_metadata(
    path: &str,
    metadata: &Metadata,
) -> Result<FileInfo, FileError> {
    let file_type = metadata.file_type();
    let kind = if file_type.is_file() {
        FileKind::File
    } else if file_type.is_dir() {
        FileKind::Directory
    } else if file_type.is_symlink() {
        FileKind::Symlink
    } else {
        return Err(FileError::new(
            FileErrorCode::Invalid,
            "Unsupported file type",
            Some(path.to_owned()),
        ));
    };
    Ok(FileInfo {
        name: paths::basename(path).to_owned(),
        path: path.to_owned(),
        kind,
        size: metadata.size(),
        mtime_ms: mtime_ms(metadata),
    })
}

/// The `lstat` of each listed name in `directory`, in the given order. An
/// entry removed between the scan and its `lstat` is left out, as a scan
/// taken just after the removal would have: a reader beside a live owner
/// (the read-only session view) lists a directory whose temporary files the
/// owner renames away at any moment, and failing the whole listing on one
/// of them fails the read.
pub(super) async fn listed_entry_infos(
    directory: &str,
    names: Vec<String>,
    cx: &Context,
) -> Result<Vec<FileInfo>, FileError> {
    let mut infos = Vec::with_capacity(names.len());
    for name in names {
        abort_result(cx, Some(directory))?;
        infos.extend(listed_entry_info(directory, &name).await?);
    }
    Ok(infos)
}

async fn listed_entry_info(directory: &str, name: &str) -> Result<Option<FileInfo>, FileError> {
    let entry_path = paths::resolve(&[directory, name]);
    let target = entry_path.clone();
    match blocking(move || std::fs::symlink_metadata(target)).await {
        Ok(metadata) => Ok(file_info_from_metadata(&entry_path, &metadata).ok()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(fs_error(error, "lstat", &entry_path)),
    }
}

/// Lossless enough path string of an OS path, as Node decodes file names.
fn path_string(path: &std::path::Path) -> String {
    path.to_string_lossy().into_owned()
}

fn symlink_refused(path: &str, cause: io::Error) -> FileError {
    FileError::new(
        FileErrorCode::Invalid,
        "Refusing to follow a symbolic link",
        Some(path.to_owned()),
    )
    .with_cause(Arc::new(cause))
}

/// `mkdir(path, { recursive, mode })`: every directory it creates gets
/// `mode` (less the umask).
async fn make_dir(path: &str, recursive: bool, mode: u32) -> Result<(), FileError> {
    blocking_fs(path, "mkdir", move |target| {
        std::fs::DirBuilder::new()
            .recursive(recursive)
            .mode(mode)
            .create(target)
    })
    .await
}

/// Six random characters of `mkdtemp`'s template.
fn random_suffix() -> String {
    const ALPHABET: &[u8] = b"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";
    uuid::Uuid::new_v4().as_bytes()[..6]
        .iter()
        .map(|byte| char::from(ALPHABET[usize::from(*byte) % ALPHABET.len()]))
        .collect()
}

/// `fs.mkdtemp(prefix)`.
async fn make_temp_dir(prefix: &str) -> Result<String, FileError> {
    loop {
        let path = format!("{prefix}{}", random_suffix());
        let target = path.clone();
        match blocking(move || std::fs::create_dir(&target)).await {
            Ok(()) => return Ok(path),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(fs_error(error, "mkdtemp", &path)),
        }
    }
}

impl NativeExecutionEnv {
    async fn watch_inner(
        &self,
        targets: &[WatchTarget],
        on_change: OnWatchChange,
        cx: &Context,
    ) -> Result<Box<dyn FileWatcher>, FileError> {
        abort_result(cx, None)?;
        let cwd = self.cwd.clone();
        let resolve = move |path: &str| resolve_path(&cwd, path);
        let watcher =
            NativeFileWatcher::open(targets, &resolve, on_change, &self.watch_options).await?;
        if let Err(error) = abort_result(cx, None) {
            watcher.close(cx).await;
            return Err(error);
        }
        Ok(Box::new(watcher))
    }

    async fn open_text_line_reader_inner(
        resolved: String,
        cx: &Context,
    ) -> Result<Box<dyn TextLineReader>, FileError> {
        let file = blocking_fs(&resolved, "open", |target| std::fs::File::open(target)).await?;
        abort_result(cx, Some(&resolved))?;
        Ok(Box::new(NativeTextLineReader::new(file, resolved)))
    }

    async fn read_text_lines_inner(
        resolved: String,
        options: ReadTextLinesOptions,
        cx: &Context,
    ) -> Result<Vec<String>, FileError> {
        let reader = Self::open_text_line_reader_inner(resolved, cx).await?;
        let mut lines = Vec::new();
        let result = loop {
            #[allow(
                clippy::cast_precision_loss,
                reason = "a line count is far below 2^53, where the conversion is exact"
            )]
            let read = lines.len() as f64;
            if options.max_lines.is_some_and(|max_lines| read >= max_lines) {
                break Ok(());
            }
            match reader.read_line(cx).await {
                Err(error) => break Err(error),
                Ok(None) => break Ok(()),
                Ok(Some(line)) => lines.push(line.text),
            }
        };
        reader.close(cx).await;
        result.map(|()| lines)
    }

    async fn read_binary_file_inner(resolved: String, cx: &Context) -> Result<Vec<u8>, FileError> {
        let mut options = OpenOptions::new();
        options.read(true);
        let read = with_file(&resolved, options, |mut file, path| {
            let mut bytes = Vec::new();
            file.read_to_end(&mut bytes)
                .map_err(|error| fs_error(error, "read", path))?;
            Ok(bytes)
        });
        with_signal(read, cx, &resolved).await
    }

    async fn open_binary_reader_inner(
        resolved: String,
        options: OpenBinaryReaderOptions,
        cx: &Context,
    ) -> Result<Box<dyn BinaryReader>, FileError> {
        let no_follow = options.no_follow;
        let target = resolved.clone();
        let (file, metadata) = tokio::task::spawn_blocking(move || {
            // Nonblocking, so opening a FIFO does not wait for a writer.
            let mut flags = OFlag::O_NONBLOCK;
            if no_follow {
                flags |= OFlag::O_NOFOLLOW;
            }
            let file = OpenOptions::new()
                .read(true)
                .custom_flags(flags.bits())
                .open(&target)
                .map_err(|error| reader_error(error, no_follow, "open", &target))?;
            let metadata = file
                .metadata()
                .map_err(|error| reader_error(error, no_follow, "fstat", &target))?;
            Ok::<_, FileError>((file, metadata))
        })
        .await
        .map_err(|error| fd_error(io::Error::other(error), "open", Some(&resolved)))??;
        if !metadata.is_file() {
            drop(file);
            return Err(if metadata.is_dir() {
                FileError::new(
                    FileErrorCode::IsDirectory,
                    "EISDIR: illegal operation on a directory, read",
                    Some(resolved),
                )
            } else {
                FileError::new(FileErrorCode::Invalid, "Not a regular file", Some(resolved))
            });
        }
        abort_result(cx, Some(&resolved))?;
        Ok(Box::new(NativeBinaryReader::new(file, resolved)))
    }

    async fn write_file_inner(
        &self,
        resolved: String,
        content: &[u8],
        mode: WriteMode,
        cx: &Context,
    ) -> Result<(), FileError> {
        let modes = self.creation.modes();
        make_dir(&paths::resolve(&[&resolved, ".."]), true, modes.dir).await?;
        abort_result(cx, Some(&resolved))?;
        let mut options = OpenOptions::new();
        options.create(true).mode(modes.file);
        let content = content.to_vec();
        let write = move |mut file: File, path: &str| {
            file.write_all(&content)
                .map_err(|error| fs_error(error, "write", path))
        };
        match mode {
            WriteMode::Replace => {
                options.write(true).truncate(true);
                with_signal(with_file(&resolved, options, write), cx, &resolved).await
            }
            WriteMode::Append => {
                options.append(true);
                with_file(&resolved, options, write).await?;
                abort_result(cx, Some(&resolved))
            }
        }
    }

    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "size is checked to be a non-negative safe integer first"
    )]
    async fn truncate_file_inner(
        resolved: String,
        size: f64,
        cx: &Context,
    ) -> Result<(), FileError> {
        if !super::line_scan::is_safe_integer(size) || size < 0.0 {
            return Err(FileError::new(
                FileErrorCode::Invalid,
                "File size must be a non-negative safe integer",
                Some(resolved),
            ));
        }
        let size = size as u64;
        let mut options = OpenOptions::new();
        options.read(true).write(true);
        with_file(&resolved, options, move |file, path| {
            file.set_len(size)
                .map_err(|error| fs_error(error, "ftruncate", path))
        })
        .await?;
        abort_result(cx, Some(&resolved))
    }

    async fn flush_inner(
        resolved: String,
        target: FlushTarget,
        cx: &Context,
    ) -> Result<(), FileError> {
        // POSIX opens a directory read-only; its fsync commits the entries.
        let (directory, code, message) = match target {
            FlushTarget::File => (false, FileErrorCode::IsDirectory, "Is a directory"),
            FlushTarget::Directory => (true, FileErrorCode::NotDirectory, "Not a directory"),
        };
        let mut options = OpenOptions::new();
        options.read(true).write(!directory);
        with_file(&resolved, options, move |file, path| {
            let metadata = file
                .metadata()
                .map_err(|error| fs_error(error, "fstat", path))?;
            // POSIX refuses to open a directory for writing; check explicitly
            // like the TS does for Windows.
            if metadata.is_dir() != directory {
                return Err(FileError::new(code, message, Some(path.to_owned())));
            }
            file.sync_all()
                .map_err(|error| fs_error(error, "fsync", path))
        })
        .await?;
        abort_result(cx, Some(&resolved))
    }

    async fn rename_file_inner(
        &self,
        source_path: &str,
        destination_path: &str,
        cx: &Context,
    ) -> Result<(), FileError> {
        let source = self.resolve(source_path);
        let destination = self.resolve(destination_path);
        abort_result(cx, Some(&destination))?;
        let (from, to) = (source.clone(), destination.clone());
        blocking(move || std::fs::rename(from, to))
            .await
            .map_err(|error| fs_error_dest(error, "rename", &source, &destination))
    }

    async fn file_info_inner(resolved: String) -> Result<FileInfo, FileError> {
        let metadata = blocking_fs(&resolved, "lstat", |target| {
            std::fs::symlink_metadata(target)
        })
        .await?;
        file_info_from_metadata(&resolved, &metadata)
    }

    async fn list_dir_inner(resolved: String, cx: &Context) -> Result<Vec<FileInfo>, FileError> {
        let names = blocking_fs(&resolved, "scandir", read_names).await?;
        listed_entry_infos(&resolved, names, cx).await
    }

    async fn open_dir_reader_inner(
        resolved: String,
        cx: &Context,
    ) -> Result<Box<dyn DirReader>, FileError> {
        let entries = blocking_fs(&resolved, "opendir", |target| std::fs::read_dir(target)).await?;
        abort_result(cx, Some(&resolved))?;
        Ok(Box::new(NativeDirReader::new(entries, resolved)))
    }

    async fn canonical_path_inner(resolved: String) -> Result<String, FileError> {
        blocking_fs(&resolved, "realpath", |target| {
            std::fs::canonicalize(target)
        })
        .await
        .map(|path| path_string(&path))
    }

    async fn exists_inner(resolved: String) -> Result<bool, FileError> {
        match Self::file_info_inner(resolved).await {
            Ok(_) => Ok(true),
            Err(error) if error.code == FileErrorCode::NotFound => Ok(false),
            Err(error) => Err(error),
        }
    }

    async fn remove_inner(resolved: String, options: RemoveOptions) -> Result<(), FileError> {
        let target = resolved.clone();
        let metadata = match blocking(move || std::fs::symlink_metadata(target)).await {
            Ok(metadata) => metadata,
            Err(error) if ignored_missing(options.force, &error) => return Ok(()),
            Err(error) => return Err(fs_error(error, "lstat", &resolved)),
        };
        if metadata.is_dir() && !options.recursive {
            // Node's ERR_FS_EISDIR is not one of the codes `toFileError` maps.
            return Err(FileError::new(
                FileErrorCode::Unknown,
                format!("Path is a directory: rm returned EISDIR (is a directory) {resolved}"),
                Some(resolved),
            ));
        }
        let target = resolved.clone();
        let is_dir = metadata.is_dir();
        let removed = tokio::task::spawn_blocking(move || {
            if is_dir {
                std::fs::remove_dir_all(&target).map_err(|error| ("rm", error))
            } else {
                std::fs::remove_file(&target).map_err(|error| ("unlink", error))
            }
        })
        .await
        .map_err(|error| fs_error(io::Error::other(error), "open", &resolved))?;
        match removed {
            Ok(()) => Ok(()),
            Err((_, error)) if ignored_missing(options.force, &error) => Ok(()),
            Err((syscall, error)) => Err(fs_error(error, syscall, &resolved)),
        }
    }

    fn kill_active_children(&self) {
        let pids: Vec<u32> = {
            let mut active = self
                .active_child_pids
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            active.drain().collect()
        };
        for pid in pids {
            exec::kill_process_tree(pid);
        }
    }
}

/// `createTempDir` of `NodeExecutionEnv`.
async fn create_temp_dir(prefix: Option<&str>, cx: &Context) -> Result<String, FileError> {
    abort_result(cx, None)?;
    let prefix = prefix.unwrap_or("tmp-");
    make_temp_dir(&paths::join(&[&paths::tmp_dir(), prefix])).await
}

/// `createTempFile` of `NodeExecutionEnv`.
pub(super) async fn create_temp_file(
    options: &TempFileOptions,
    cx: &Context,
) -> Result<String, FileError> {
    let dir = create_temp_dir(Some("tmp-"), cx).await?;
    let name = format!(
        "{}{}{}",
        options.prefix.as_deref().unwrap_or(""),
        uuid::Uuid::new_v4(),
        options.suffix.as_deref().unwrap_or("")
    );
    let file_path = paths::join(&[&dir, &name]);
    blocking_fs(&file_path, "open", |target| std::fs::write(target, b"")).await?;
    Ok(file_path)
}

fn reader_error(error: io::Error, no_follow: bool, syscall: &str, path: &str) -> FileError {
    // O_NOFOLLOW reports a final-component symlink as ELOOP (EMLINK
    // on some BSDs).
    if no_follow && matches!(uv_code(&error), "ELOOP" | "EMLINK") {
        return symlink_refused(path, error);
    }
    if syscall == "open" {
        fs_error(error, syscall, path)
    } else {
        fd_error(error, syscall, Some(path))
    }
}

impl FileSystem for NativeExecutionEnv {
    fn id(&self) -> &str {
        Self::ID
    }

    fn cwd(&self) -> &str {
        &self.cwd
    }

    fn absolute_path<'a>(
        &'a self,
        path: &'a str,
        _cx: &'a Context,
    ) -> BoxFuture<'a, Result<String, FileError>> {
        Box::pin(async move { Ok(self.resolve(path)) })
    }

    fn join_path<'a>(
        &'a self,
        parts: &'a [&'a str],
        _cx: &'a Context,
    ) -> BoxFuture<'a, Result<String, FileError>> {
        Box::pin(async move { Ok(paths::join(parts)) })
    }

    fn read_text_file<'a>(
        &'a self,
        path: &'a str,
        cx: &'a Context,
    ) -> BoxFuture<'a, Result<String, FileError>> {
        self.at_path(path, cx, move |resolved| async move {
            let bytes = Self::read_binary_file_inner(resolved, cx).await?;
            Ok(super::decode::Utf8Decoder::new().decode_all(&bytes))
        })
    }

    fn open_text_line_reader<'a>(
        &'a self,
        path: &'a str,
        cx: &'a Context,
    ) -> BoxFuture<'a, Result<Box<dyn TextLineReader>, FileError>> {
        self.at_path(path, cx, |resolved| {
            Self::open_text_line_reader_inner(resolved, cx)
        })
    }

    fn read_text_lines<'a>(
        &'a self,
        path: &'a str,
        options: ReadTextLinesOptions,
        cx: &'a Context,
    ) -> BoxFuture<'a, Result<Vec<String>, FileError>> {
        if options.max_lines.is_some_and(|max_lines| max_lines <= 0.0) {
            return Box::pin(async { Ok(Vec::new()) });
        }
        self.at_path(path, cx, move |resolved| {
            Self::read_text_lines_inner(resolved, options, cx)
        })
    }

    fn read_binary_file<'a>(
        &'a self,
        path: &'a str,
        cx: &'a Context,
    ) -> BoxFuture<'a, Result<Vec<u8>, FileError>> {
        self.at_path(path, cx, |resolved| {
            Self::read_binary_file_inner(resolved, cx)
        })
    }

    fn open_binary_reader<'a>(
        &'a self,
        path: &'a str,
        options: OpenBinaryReaderOptions,
        cx: &'a Context,
    ) -> BoxFuture<'a, Result<Box<dyn BinaryReader>, FileError>> {
        self.at_path(path, cx, move |resolved| {
            Self::open_binary_reader_inner(resolved, options, cx)
        })
    }

    fn write_file<'a>(
        &'a self,
        path: &'a str,
        content: &'a [u8],
        cx: &'a Context,
    ) -> BoxFuture<'a, Result<(), FileError>> {
        self.at_path(path, cx, |resolved| {
            self.write_file_inner(resolved, content, WriteMode::Replace, cx)
        })
    }

    fn append_file<'a>(
        &'a self,
        path: &'a str,
        content: &'a [u8],
        cx: &'a Context,
    ) -> BoxFuture<'a, Result<(), FileError>> {
        self.at_path(path, cx, |resolved| {
            self.write_file_inner(resolved, content, WriteMode::Append, cx)
        })
    }

    fn truncate_file<'a>(
        &'a self,
        path: &'a str,
        size: f64,
        cx: &'a Context,
    ) -> BoxFuture<'a, Result<(), FileError>> {
        self.at_path(path, cx, move |resolved| {
            Self::truncate_file_inner(resolved, size, cx)
        })
    }

    fn flush_file<'a>(
        &'a self,
        path: &'a str,
        cx: &'a Context,
    ) -> BoxFuture<'a, Result<(), FileError>> {
        self.at_path(path, cx, |resolved| {
            Self::flush_inner(resolved, FlushTarget::File, cx)
        })
    }

    fn flush_directory<'a>(
        &'a self,
        path: &'a str,
        cx: &'a Context,
    ) -> BoxFuture<'a, Result<(), FileError>> {
        self.at_path(path, cx, |resolved| {
            Self::flush_inner(resolved, FlushTarget::Directory, cx)
        })
    }

    fn rename_file<'a>(
        &'a self,
        source_path: &'a str,
        destination_path: &'a str,
        cx: &'a Context,
    ) -> BoxFuture<'a, Result<(), FileError>> {
        Box::pin(self.rename_file_inner(source_path, destination_path, cx))
    }

    fn file_info<'a>(
        &'a self,
        path: &'a str,
        cx: &'a Context,
    ) -> BoxFuture<'a, Result<FileInfo, FileError>> {
        self.at_path(path, cx, Self::file_info_inner)
    }

    fn list_dir<'a>(
        &'a self,
        path: &'a str,
        cx: &'a Context,
    ) -> BoxFuture<'a, Result<Vec<FileInfo>, FileError>> {
        self.at_path(path, cx, |resolved| Self::list_dir_inner(resolved, cx))
    }

    fn open_dir_reader<'a>(
        &'a self,
        path: &'a str,
        cx: &'a Context,
    ) -> BoxFuture<'a, Result<Box<dyn DirReader>, FileError>> {
        self.at_path(path, cx, |resolved| {
            Self::open_dir_reader_inner(resolved, cx)
        })
    }

    fn watch<'a>(
        &'a self,
        targets: &'a [WatchTarget],
        on_change: OnWatchChange,
        cx: &'a Context,
    ) -> BoxFuture<'a, Result<Box<dyn FileWatcher>, FileError>> {
        Box::pin(self.watch_inner(targets, on_change, cx))
    }

    fn canonical_path<'a>(
        &'a self,
        path: &'a str,
        cx: &'a Context,
    ) -> BoxFuture<'a, Result<String, FileError>> {
        self.at_path(path, cx, Self::canonical_path_inner)
    }

    fn exists<'a>(
        &'a self,
        path: &'a str,
        cx: &'a Context,
    ) -> BoxFuture<'a, Result<bool, FileError>> {
        self.at_path(path, cx, Self::exists_inner)
    }

    fn create_dir<'a>(
        &'a self,
        path: &'a str,
        options: CreateDirOptions,
        cx: &'a Context,
    ) -> BoxFuture<'a, Result<(), FileError>> {
        self.at_path(path, cx, move |resolved| async move {
            make_dir(&resolved, options.recursive, self.creation.modes().dir).await
        })
    }

    fn remove<'a>(
        &'a self,
        path: &'a str,
        options: RemoveOptions,
        cx: &'a Context,
    ) -> BoxFuture<'a, Result<(), FileError>> {
        self.at_path(path, cx, move |resolved| {
            Self::remove_inner(resolved, options)
        })
    }

    fn create_temp_dir<'a>(
        &'a self,
        prefix: Option<&'a str>,
        cx: &'a Context,
    ) -> BoxFuture<'a, Result<String, FileError>> {
        Box::pin(create_temp_dir(prefix, cx))
    }

    fn create_temp_file<'a>(
        &'a self,
        options: TempFileOptions,
        cx: &'a Context,
    ) -> BoxFuture<'a, Result<String, FileError>> {
        Box::pin(async move { create_temp_file(&options, cx).await })
    }

    fn cleanup<'a>(&'a self, _cx: &'a Context) -> BoxFuture<'a, ()> {
        Box::pin(async move { self.kill_active_children() })
    }
}

impl Shell for NativeExecutionEnv {
    fn exec<'a>(
        &'a self,
        command: &'a ExecCommand,
        options: &'a ShellExecOptions,
        cx: &'a Context,
    ) -> BoxFuture<'a, Result<ShellExecResult, ExecutionError>> {
        Box::pin(exec::exec(self, command, options, cx))
    }

    fn cleanup<'a>(&'a self, _cx: &'a Context) -> BoxFuture<'a, ()> {
        Box::pin(async move { self.kill_active_children() })
    }
}
