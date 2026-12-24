mod decode;
mod line_scan;
mod native;
mod native_watch;
mod node_error;

use std::collections::BTreeMap;
use std::error::Error;
use std::fmt;
use std::sync::Arc;

use eukhe_chord::context::Context;
use futures::future::BoxFuture;

pub use decode::{range_decoder, starts_with_bom, StreamDecoder, Utf8Decoder};
pub use line_scan::{InvalidLineRange, LineScanner};
pub use native::{CreationModes, NativeExecutionEnv, NativeExecutionEnvOptions};
pub use native_watch::NativeWatchOptions;

pub type ErrorCause = Arc<dyn Error + Send + Sync + 'static>;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FileKind {
  File,
  Directory,
  Symlink,
}

impl FileKind {
  #[must_use]
  pub fn as_str(self) -> &'static str {
    match self {
      Self::File => "file",
      Self::Directory => "directory",
      Self::Symlink => "symlink",
    }
  }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FileErrorCode {
  Aborted,
  NotFound,
  PermissionDenied,
  NotDirectory,
  IsDirectory,
  Invalid,
  NotSupported,
  Unknown,
}

impl FileErrorCode {
  #[must_use]
  pub fn as_str(self) -> &'static str {
    match self {
      Self::Aborted => "aborted",
      Self::NotFound => "not_found",
      Self::PermissionDenied => "permission_denied",
      Self::NotDirectory => "not_directory",
      Self::IsDirectory => "is_directory",
      Self::Invalid => "invalid",
      Self::NotSupported => "not_supported",
      Self::Unknown => "unknown",
    }
  }
}

impl fmt::Display for FileErrorCode {
  fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
    formatter.write_str(self.as_str())
  }
}

#[derive(Clone, Debug, thiserror::Error)]
#[error("{message}")]
pub struct FileError {
  pub code: FileErrorCode,
  pub message: String,
  pub path: Option<String>,
  #[source]
  pub cause: Option<ErrorCause>,
}

impl FileError {
  pub const NAME: &'static str = "FileError";

  #[must_use]
  pub fn new(code: FileErrorCode, message: impl Into<String>, path: Option<String>) -> Self {
    Self {
      code,
      message: message.into(),
      path,
      cause: None,
    }
  }

  #[must_use]
  pub fn with_cause(mut self, cause: ErrorCause) -> Self {
    self.cause = Some(cause);
    self
  }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ExecutionErrorCode {
  Aborted,
  Timeout,
  ShellUnavailable,
  SpawnError,
  CallbackError,
  Unknown,
}

impl ExecutionErrorCode {
  #[must_use]
  pub fn as_str(self) -> &'static str {
    match self {
      Self::Aborted => "aborted",
      Self::Timeout => "timeout",
      Self::ShellUnavailable => "shell_unavailable",
      Self::SpawnError => "spawn_error",
      Self::CallbackError => "callback_error",
      Self::Unknown => "unknown",
    }
  }
}

impl fmt::Display for ExecutionErrorCode {
  fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
    formatter.write_str(self.as_str())
  }
}

#[derive(Clone, Debug, thiserror::Error)]
#[error("{message}")]
pub struct ExecutionError {
  pub code: ExecutionErrorCode,
  pub message: String,
  pub spill_path: Option<String>,
  #[source]
  pub cause: Option<ErrorCause>,
}

impl ExecutionError {
  pub const NAME: &'static str = "ExecutionError";

  #[must_use]
  pub fn new(code: ExecutionErrorCode, message: impl Into<String>) -> Self {
    Self {
      code,
      message: message.into(),
      spill_path: None,
      cause: None,
    }
  }

  #[must_use]
  pub fn with_cause(mut self, cause: ErrorCause) -> Self {
    self.cause = Some(cause);
    self
  }
}

#[derive(Clone, Debug, PartialEq)]
pub struct FileInfo {
  pub name: String,
  pub path: String,
  pub kind: FileKind,
  pub size: u64,
  pub mtime_ms: f64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TextLine {
  pub text: String,
  pub terminated: bool,
}

pub trait TextLineReader: Send + Sync {
  fn read_line<'a>(&'a self, cx: &'a Context)
    -> BoxFuture<'a, Result<Option<TextLine>, FileError>>;
  fn close<'a>(&'a self, cx: &'a Context) -> BoxFuture<'a, ()>;
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LineRange {
  pub start_line: f64,
  pub end_line: Option<f64>,
}

pub trait BinaryReader: Send + Sync {
  fn info<'a>(&'a self, cx: &'a Context) -> BoxFuture<'a, Result<FileInfo, FileError>>;
  fn read<'a>(
    &'a self,
    offset: f64,
    length: f64,
    cx: &'a Context,
  ) -> BoxFuture<'a, Result<Vec<u8>, FileError>>;
  fn scan_lines<'a>(
    &'a self,
    range: LineRange,
    cx: &'a Context,
  ) -> BoxFuture<'a, Result<LineScan, FileError>>;
  fn close<'a>(&'a self, cx: &'a Context) -> BoxFuture<'a, ()>;
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WatchExclude {
  pub hidden: bool,
  pub names: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WatchTarget {
  pub path: String,
  pub recursive: bool,
  pub exclude: WatchExclude,
}

#[derive(Clone, Debug)]
pub enum WatchChange {
  Paths(Vec<String>),
  Overflow,
  Error(FileError),
}

pub type OnWatchChange = Arc<dyn Fn(WatchChange) + Send + Sync>;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum WatchMode {
  Native,
  Polling,
}

impl WatchMode {
  #[must_use]
  pub fn as_str(self) -> &'static str {
    match self {
      Self::Native => "native",
      Self::Polling => "polling",
    }
  }
}

pub trait FileWatcher: Send + Sync {
  fn mode(&self) -> WatchMode;
  fn close<'a>(&'a self, cx: &'a Context) -> BoxFuture<'a, ()>;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LineScan {
  pub newlines: u64,
  pub start: u64,
  pub end: u64,
  pub first_line_end: u64,
  pub last_line_start: u64,
  pub selected_bytes: u64,
  pub first_line_bytes: u64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct DirPage {
  pub entries: Vec<FileInfo>,
  pub done: bool,
}

pub trait DirReader: Send + Sync {
  fn next<'a>(
    &'a self,
    max_entries: f64,
    cx: &'a Context,
  ) -> BoxFuture<'a, Result<DirPage, FileError>>;
  fn close<'a>(&'a self, cx: &'a Context) -> BoxFuture<'a, ()>;
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ReadTextLinesOptions {
  pub max_lines: Option<f64>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct OpenBinaryReaderOptions {
  pub no_follow: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CreateDirOptions {
  pub recursive: bool,
}

impl Default for CreateDirOptions {
  fn default() -> Self {
    Self { recursive: true }
  }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RemoveOptions {
  pub recursive: bool,
  pub force: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TempFileOptions {
  pub prefix: Option<String>,
  pub suffix: Option<String>,
}

pub trait FileSystem: Send + Sync {
  fn id(&self) -> &str;
  fn cwd(&self) -> &str;
  fn absolute_path<'a>(
    &'a self,
    path: &'a str,
    cx: &'a Context,
  ) -> BoxFuture<'a, Result<String, FileError>>;
  fn join_path<'a>(
    &'a self,
    parts: &'a [&'a str],
    cx: &'a Context,
  ) -> BoxFuture<'a, Result<String, FileError>>;
  fn read_text_file<'a>(
    &'a self,
    path: &'a str,
    cx: &'a Context,
  ) -> BoxFuture<'a, Result<String, FileError>>;
  fn open_text_line_reader<'a>(
    &'a self,
    path: &'a str,
    cx: &'a Context,
  ) -> BoxFuture<'a, Result<Box<dyn TextLineReader>, FileError>>;
  fn read_text_lines<'a>(
    &'a self,
    path: &'a str,
    options: ReadTextLinesOptions,
    cx: &'a Context,
  ) -> BoxFuture<'a, Result<Vec<String>, FileError>>;
  fn read_binary_file<'a>(
    &'a self,
    path: &'a str,
    cx: &'a Context,
  ) -> BoxFuture<'a, Result<Vec<u8>, FileError>>;
  fn open_binary_reader<'a>(
    &'a self,
    path: &'a str,
    options: OpenBinaryReaderOptions,
    cx: &'a Context,
  ) -> BoxFuture<'a, Result<Box<dyn BinaryReader>, FileError>>;
  fn write_file<'a>(
    &'a self,
    path: &'a str,
    content: &'a [u8],
    cx: &'a Context,
  ) -> BoxFuture<'a, Result<(), FileError>>;
  fn append_file<'a>(
    &'a self,
    path: &'a str,
    content: &'a [u8],
    cx: &'a Context,
  ) -> BoxFuture<'a, Result<(), FileError>>;
  fn truncate_file<'a>(
    &'a self,
    path: &'a str,
    size: f64,
    cx: &'a Context,
  ) -> BoxFuture<'a, Result<(), FileError>>;
  fn flush_file<'a>(
    &'a self,
    path: &'a str,
    cx: &'a Context,
  ) -> BoxFuture<'a, Result<(), FileError>>;
  fn flush_directory<'a>(
    &'a self,
    path: &'a str,
    cx: &'a Context,
  ) -> BoxFuture<'a, Result<(), FileError>>;
  fn rename_file<'a>(
    &'a self,
    source_path: &'a str,
    destination_path: &'a str,
    cx: &'a Context,
  ) -> BoxFuture<'a, Result<(), FileError>>;
  fn file_info<'a>(
    &'a self,
    path: &'a str,
    cx: &'a Context,
  ) -> BoxFuture<'a, Result<FileInfo, FileError>>;
  fn list_dir<'a>(
    &'a self,
    path: &'a str,
    cx: &'a Context,
  ) -> BoxFuture<'a, Result<Vec<FileInfo>, FileError>>;
  fn open_dir_reader<'a>(
    &'a self,
    path: &'a str,
    cx: &'a Context,
  ) -> BoxFuture<'a, Result<Box<dyn DirReader>, FileError>>;
  fn watch<'a>(
    &'a self,
    targets: &'a [WatchTarget],
    on_change: OnWatchChange,
    cx: &'a Context,
  ) -> BoxFuture<'a, Result<Box<dyn FileWatcher>, FileError>>;
  fn canonical_path<'a>(
    &'a self,
    path: &'a str,
    cx: &'a Context,
  ) -> BoxFuture<'a, Result<String, FileError>>;
  fn exists<'a>(&'a self, path: &'a str, cx: &'a Context)
    -> BoxFuture<'a, Result<bool, FileError>>;
  fn create_dir<'a>(
    &'a self,
    path: &'a str,
    options: CreateDirOptions,
    cx: &'a Context,
  ) -> BoxFuture<'a, Result<(), FileError>>;
  fn remove<'a>(
    &'a self,
    path: &'a str,
    options: RemoveOptions,
    cx: &'a Context,
  ) -> BoxFuture<'a, Result<(), FileError>>;
  fn create_temp_dir<'a>(
    &'a self,
    prefix: Option<&'a str>,
    cx: &'a Context,
  ) -> BoxFuture<'a, Result<String, FileError>>;
  fn create_temp_file<'a>(
    &'a self,
    options: TempFileOptions,
    cx: &'a Context,
  ) -> BoxFuture<'a, Result<String, FileError>>;
  fn cleanup<'a>(&'a self, cx: &'a Context) -> BoxFuture<'a, ()>;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ShellSpillOptions {
  pub after_bytes: u64,
  pub after_lines: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShellExecResult {
  pub exit_code: i32,
  pub spill_path: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum OutputStream {
  Stdout,
  Stderr,
}

impl OutputStream {
  #[must_use]
  pub fn as_str(self) -> &'static str {
    match self {
      Self::Stdout => "stdout",
      Self::Stderr => "stderr",
    }
  }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShellOutputWindow {
  pub max_bytes: u64,
  pub max_lines: u64,
  pub min_interval_ms: f64,
  pub bytes_per_second: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ShellOutputSkip {
  pub bytes: u64,
  pub newlines: u64,
  pub ends_with_newline: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ShellOutputInfo {
  pub stream: OutputStream,
  pub skipped: Option<ShellOutputSkip>,
}

pub type OutputCallbackError = Box<dyn Error + Send + Sync + 'static>;

pub type OnShellOutput =
  Arc<dyn Fn(&str, &Context, &ShellOutputInfo) -> Result<(), OutputCallbackError> + Send + Sync>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ExecCommand {
  Shell(String),
  Argv(Vec<String>),
}

#[derive(Clone, Default)]
pub struct ShellExecOptions {
  pub cwd: Option<String>,
  pub env: Option<BTreeMap<String, String>>,
  pub inherit_env: Option<bool>,
  pub timeout: Option<f64>,
  pub on_output: Option<OnShellOutput>,
  pub spill: Option<ShellSpillOptions>,
  pub window: Option<ShellOutputWindow>,
}

impl fmt::Debug for ShellExecOptions {
  fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
    formatter
      .debug_struct("ShellExecOptions")
      .field("cwd", &self.cwd)
      .field("env", &self.env)
      .field("inherit_env", &self.inherit_env)
      .field("timeout", &self.timeout)
      .field("on_output", &self.on_output.as_ref().map(|_| "Fn"))
      .field("spill", &self.spill)
      .field("window", &self.window)
      .finish()
  }
}

pub trait Shell: Send + Sync {
  fn exec<'a>(
    &'a self,
    command: &'a ExecCommand,
    options: &'a ShellExecOptions,
    cx: &'a Context,
  ) -> BoxFuture<'a, Result<ShellExecResult, ExecutionError>>;
  fn cleanup<'a>(&'a self, cx: &'a Context) -> BoxFuture<'a, ()>;
}

pub trait ExecutionEnv: FileSystem + Shell {}

impl<T: FileSystem + Shell> ExecutionEnv for T {}
