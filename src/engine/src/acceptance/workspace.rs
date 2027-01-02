use std::fmt::Write as _;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::process::Stdio;

use eukhe_chord::context::Context;
use eukhe_durable::entries::{TOOL_RESULT_ENTRY, USER_ENTRY};
use eukhe_durable::harness::{Conversation, ConversationEntryQuery};
use eukhe_durable::session::{SessionError, SessionResult};
use eukhe_durable::types::{EntryRecord, ScanOrder};
use eukhe_types::input_origin::InputOrigin;
use eukhe_types::pi_ai::{Message, UserContent, UserContentBlock};
use sha2::{Digest, Sha256};

use crate::orchestration::agent_messaging::AGENT_MESSAGE_CUSTOM_TYPE;
use crate::storage::entries::{CustomEntryData, BASH_ENTRY, CUSTOM_ENTRY};

const PAGE: usize = 64;
const MAX_PREVIEW_FILE: u64 = 4 << 20;
pub(super) const MAX_FILES: usize = 20_000;
// Pool the previous per-file hashing allowance across the scan.
const MAX_HASH_BYTES: u64 = MAX_FILES as u64 * (4 << 20);
const MAX_GIT_BYTES: u64 = 8 << 20;
const MAX_ENTRIES: usize = 2 * MAX_FILES;
const MAX_COMMITTED_CHARS: usize = 24_000;
const MAX_STATE: u64 = 99_999_999_999_999;
const SKIPPED_DIRS: &[&str] = &[
  ".git",
  ".jj",
  "target",
  "node_modules",
  "__pycache__",
  ".venv",
];

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Marks {
  effect: u64,
  user: u64,
}

fn is_effect(entry: &EntryRecord) -> bool {
  entry.kind == TOOL_RESULT_ENTRY.kind() || entry.kind == BASH_ENTRY.kind()
}

fn is_users(entry: &EntryRecord) -> bool {
  if entry.kind == USER_ENTRY.kind() {
    return USER_ENTRY
      .narrow(entry.clone())
      .ok()
      .flatten()
      .is_some_and(|user| user.data().origin == InputOrigin::User);
  }
  entry.kind == CUSTOM_ENTRY.kind() && entry.model.is_some() && is_parents_message(entry)
}

fn is_parents_message(entry: &EntryRecord) -> bool {
  let Some(data) = entry
    .data
    .as_ref()
    .and_then(|data| serde_json::to_value(data).ok())
    .and_then(|data| serde_json::from_value::<CustomEntryData>(data).ok())
  else {
    return false;
  };
  data.custom_type == AGENT_MESSAGE_CUSTOM_TYPE
    && data
      .details
      .as_ref()
      .and_then(|details| details.get("fromRelationship"))
      .and_then(serde_json::Value::as_str)
      == Some("parent")
}

async fn marks(conversation: &Conversation, cx: &Context) -> SessionResult<Marks> {
  let mut found = Marks::default();
  let mut pages = conversation.entry_pages(ConversationEntryQuery::default(), PAGE, cx);
  while let Some(entries) = pages.next_page().await? {
    for entry in &entries {
      if found.effect == 0 && is_effect(entry) {
        found.effect = entry.id.get();
      }
      if found.user == 0 && is_users(entry) {
        found.user = entry.id.get();
      }
      if found.effect != 0 && found.user != 0 {
        return Ok(found);
      }
    }
  }
  Ok(found)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct StateParts {
  marks: Marks,
  print: Option<[u8; 32]>,
}

impl StateParts {
  pub(crate) fn state(&self) -> u64 {
    if self.print.is_none() && self.marks == Marks::default() {
      return 0;
    }
    let print = self.print.unwrap_or([0; 32]);
    let mut hasher = Sha256::new();
    hasher.update(self.marks.effect.to_le_bytes());
    hasher.update(self.marks.user.to_le_bytes());
    hasher.update(print);
    let digest = hasher.finalize();
    let mut head = [0_u8; 8];
    head.copy_from_slice(&digest[..8]);
    u64::from_le_bytes(head) % MAX_STATE + 1
  }

  pub(crate) fn moved_in_workspace_only(&self, earlier: &Self) -> bool {
    self.marks == earlier.marks
  }
}

pub(crate) async fn state_parts(
  conversation: &Conversation,
  workspace: Option<&Path>,
  cx: &Context,
) -> SessionResult<StateParts> {
  let marks = marks(conversation, cx).await?;
  let print = if let Some(cwd) = workspace {
    Some(fingerprint(cwd).await?)
  } else {
    None
  };
  Ok(StateParts { marks, print })
}

async fn fingerprint(cwd: &Path) -> SessionResult<[u8; 32]> {
  let cwd = cwd.to_path_buf();
  tokio::task::spawn_blocking(move || fingerprint_blocking(&cwd))
    .await
    .map_err(SessionError::other)?
    .map_err(SessionError::error)
}

fn may_have_repository(dir: &Path) -> bool {
  let Ok(mut path) = dir.canonicalize() else {
    return true;
  };
  loop {
    for marker in [".git", "HEAD"] {
      path.push(marker);
      if !path
        .symlink_metadata()
        .is_err_and(|error| error.kind() == std::io::ErrorKind::NotFound)
      {
        return true;
      }
      path.pop();
    }
    if !path.pop() {
      return false;
    }
  }
}

pub(super) fn git_output(dir: &Path, args: &[&str]) -> io::Result<Option<Vec<u8>>> {
  if !may_have_repository(dir) {
    return Ok(None);
  }
  let mut child = crate::storage::workspace_snapshot::git::git_command(args, dir)
    .into_std()
    .env("GIT_OPTIONAL_LOCKS", "0")
    .stdin(Stdio::null())
    .stderr(Stdio::null())
    .stdout(Stdio::piped())
    .spawn()?;
  let mut bytes = Vec::new();
  let result = child
    .stdout
    .take()
    .ok_or_else(|| io::Error::other("missing git stdout"))
    .and_then(|stdout| stdout.take(MAX_GIT_BYTES + 1).read_to_end(&mut bytes));
  if result.is_err() || bytes.len() as u64 > MAX_GIT_BYTES {
    drop(child.kill());
    drop(child.wait());
    result?;
    return Err(io::Error::other(format!(
      "git {} exceeds {MAX_GIT_BYTES} bytes; reduce workspace changes before verification",
      args[0]
    )));
  }
  Ok(child.wait()?.success().then_some(bytes))
}

pub(super) fn git(dir: &Path, args: &[&str]) -> io::Result<Vec<u8>> {
  git_output(dir, args)?
    .ok_or_else(|| io::Error::other(format!("git {} failed during verification", args[0])))
}

pub(super) fn git_toplevel(dir: &Path) -> io::Result<Option<PathBuf>> {
  Ok(
    git_output(dir, &["rev-parse", "--show-toplevel"])?
      .map(|top| join_git_path(Path::new(""), top.strip_suffix(b"\n").unwrap_or(&top))),
  )
}

pub(crate) const EMPTY_TREE: &str = "4b825dc642cb6eb9a060e54bf8d69288fbee4904";

pub(super) async fn committed_work(
  cwd: &Path,
  baseline: Option<String>,
) -> SessionResult<Option<String>> {
  let cwd = cwd.to_path_buf();
  tokio::task::spawn_blocking(move || committed_blocking(&cwd, baseline.as_deref()))
    .await
    .map_err(SessionError::other)?
    .map_err(SessionError::other)
}

fn committed_blocking(cwd: &Path, baseline: Option<&str>) -> io::Result<Option<String>> {
  if git_output(cwd, &["rev-parse", "--verify", "--quiet", "HEAD"])?.is_none() {
    return Ok(None);
  }
  let range = baseline.map_or_else(|| "HEAD".to_owned(), |base| format!("{base}..HEAD"));
  let log = git(
    cwd,
    &[
      "log",
      "--no-color",
      "--decorate=short",
      "--stat",
      &range,
      "--",
    ],
  )?;
  if log.is_empty() {
    return Ok(None);
  }
  let mut evidence = Preview::new(MAX_COMMITTED_CHARS);
  evidence.append("Commits since the checks were set (`git log --stat`):\n");
  evidence.append(String::from_utf8_lossy(&log).trim_end());
  drop(log);
  evidence
    .append("\n\nTheir changes (`git diff` from the commit the checks were set on to `HEAD`):\n");
  if evidence.remaining.is_none() {
    return Ok(Some(evidence.finish()));
  }
  let base = baseline.unwrap_or(EMPTY_TREE);
  let diff = git(
    cwd,
    &["diff", "--no-color", "--no-ext-diff", base, "HEAD", "--"],
  )?;
  evidence.append(String::from_utf8_lossy(&diff).trim_end());
  Ok(Some(evidence.finish()))
}

fn fingerprint_blocking(cwd: &Path) -> Result<[u8; 32], String> {
  let mut hasher = Sha256::new();
  if let Some(top) = git_toplevel(cwd).map_err(|error| error.to_string())? {
    hasher.update(b"git\0");
    hash_git(&top, &mut hasher).map_err(|error| error.to_string())?;
  } else {
    hasher.update(b"dir\0");
    hash_dir(cwd, &mut hasher).map_err(|error| error.to_string())?;
  }
  let mut print = [0_u8; 32];
  print.copy_from_slice(&hasher.finalize());
  Ok(print)
}

fn field(hasher: &mut Sha256, bytes: &[u8]) {
  hasher.update((bytes.len() as u64).to_le_bytes());
  hasher.update(bytes);
}

fn hash_git(top: &Path, hasher: &mut Sha256) -> io::Result<()> {
  let head = git_output(top, &["rev-parse", "--verify", "--quiet", "HEAD"])?;
  field(hasher, head.as_deref().unwrap_or_default());
  for args in [
    &[
      "diff",
      "--cached",
      "--binary",
      "--no-ext-diff",
      "--no-color",
    ][..],
    &["diff", "--binary", "--no-ext-diff", "--no-color"][..],
  ] {
    field(hasher, &git(top, args)?);
  }
  let untracked = git(top, &["ls-files", "--others", "--exclude-standard", "-z"])?;
  let mut count = 0_usize;
  let mut remaining = MAX_HASH_BYTES;
  for path in untracked
    .split(|byte| *byte == 0)
    .filter(|path| !path.is_empty())
  {
    count += 1;
    if count > MAX_FILES {
      return Err(too_many_files());
    }
    field(hasher, path);
    hash_file(&join_git_path(top, path), hasher, &mut remaining)?;
  }
  hasher.update(count.to_le_bytes());
  Ok(())
}

fn join_git_path(top: &Path, raw: &[u8]) -> PathBuf {
  #[cfg(unix)]
  {
    use std::os::unix::ffi::OsStrExt;
    top.join(Path::new(std::ffi::OsStr::from_bytes(raw)))
  }
  #[cfg(not(unix))]
  {
    top.join(String::from_utf8_lossy(raw).as_ref())
  }
}

fn field_path(hasher: &mut Sha256, path: &Path) {
  #[cfg(unix)]
  {
    use std::os::unix::ffi::OsStrExt;
    field(hasher, path.as_os_str().as_bytes());
  }
  #[cfg(not(unix))]
  {
    field(hasher, path.to_string_lossy().as_bytes());
  }
}

fn hash_file(path: &Path, hasher: &mut Sha256, remaining: &mut u64) -> io::Result<()> {
  let meta = match path.symlink_metadata() {
    Ok(meta) => meta,
    Err(error) if error.kind() == io::ErrorKind::NotFound => {
      field(hasher, b"gone");
      return Ok(());
    }
    Err(error) => return Err(error),
  };
  if meta.is_file() {
    let size = meta.len();
    *remaining = remaining.checked_sub(size).ok_or_else(|| {
      io::Error::other(format!(
        "verification exceeds {MAX_HASH_BYTES} bytes; exclude generated files or narrow the workspace"
      ))
    })?;
    let mut file = open_regular(path, &meta)?.take(size + 1);
    let mut digest = Sha256::new();
    if io::copy(&mut file, &mut digest)? != size {
      return Err(io::Error::other(format!(
        "{} changed size during verification",
        path.display()
      )));
    }
    field(hasher, &digest.finalize());
  } else {
    hash_meta(&meta, hasher);
  }
  Ok(())
}

fn hash_meta(meta: &std::fs::Metadata, hasher: &mut Sha256) {
  let modified = meta
    .modified()
    .ok()
    .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
    .map_or(0, |since| since.as_nanos());
  hasher.update(meta.len().to_le_bytes());
  hasher.update(modified.to_le_bytes());
}

pub(super) type Sources = std::collections::BTreeMap<String, String>;

fn source(path: &str) -> bool {
  if let Some(language) = crate::orchestration::stream_rules::language(path) {
    return !matches!(language, "json" | "yaml");
  }
  matches!(
    Path::new(path).extension().and_then(|ext| ext.to_str()),
    Some("bend" | "zig" | "sql" | "vue" | "svelte" | "ml" | "nu" | "nix")
  )
}

pub(super) fn sources(cwd: &Path, baseline: Option<&str>) -> io::Result<Sources> {
  let mut files = Sources::new();
  let mut remaining = MAX_HASH_BYTES;
  let mut observe = |path: &Path, relative: &Path| {
    let Some(name) = relative.to_str().filter(|name| source(name)) else {
      return Ok(());
    };
    let mut digest = Sha256::new();
    hash_file(path, &mut digest, &mut remaining)?;
    files.insert(name.to_owned(), format!("{:x}", digest.finalize()));
    Ok(())
  };
  if git_toplevel(cwd)?.is_some() {
    let paths = git(
      cwd,
      &[
        "diff",
        "--relative",
        "--no-ext-diff",
        "--no-renames",
        "--name-only",
        "-z",
        baseline.unwrap_or(EMPTY_TREE),
        "--",
      ],
    )?;
    let untracked = git(cwd, &["ls-files", "--others", "--exclude-standard", "-z"])?;
    for (index, path) in [paths, untracked]
      .iter()
      .flat_map(|out| out.split(|byte| *byte == 0))
      .filter(|path| !path.is_empty())
      .enumerate()
    {
      if index >= MAX_FILES {
        return Err(too_many_files());
      }
      let relative = join_git_path(Path::new(""), path);
      observe(&cwd.join(&relative), &relative)?;
    }
  } else {
    visit_files(cwd, &mut observe)?;
  }
  Ok(files)
}

pub(super) fn source_changes(
  cwd: &Path,
  before: &Sources,
  baseline: Option<&str>,
) -> io::Result<Option<String>> {
  let after = sources(cwd, baseline)?;
  if &after == before {
    return Ok(None);
  }
  let mut changes = String::from("Files changed during this task, as they are now:");
  let removed = before.keys().filter(|path| !after.contains_key(*path));
  let edited = after
    .keys()
    .filter(|path| before.get(*path) != after.get(*path));
  for path in removed.chain(edited) {
    let Some(left) = super::evidence::MAX_FILES_CHARS.checked_sub(changes.len()) else {
      changes.push_str("\n[more changes not shown]");
      break;
    };
    let file = cwd.join(path);
    let _ = write!(changes, "\n--- {path}\n");
    match file.symlink_metadata() {
      Ok(meta)
        if meta.is_file()
          && meta.len() <= MAX_PREVIEW_FILE
          && file.canonicalize().is_ok_and(|real| real.starts_with(cwd)) =>
      {
        match preview(&file, left) {
          Ok(content) => changes.push_str(&content),
          Err(_) => changes.push_str("[unreadable]"),
        }
      }
      Err(error) if error.kind() == std::io::ErrorKind::NotFound => changes.push_str("[removed]"),
      _ => changes.push_str("[not shown]"),
    }
  }
  Ok(Some(changes))
}

fn too_many_files() -> io::Error {
  io::Error::other(format!(
    "verification exceeds {MAX_FILES} files; exclude generated files or narrow the workspace"
  ))
}

fn hash_dir(root: &Path, hasher: &mut Sha256) -> io::Result<()> {
  let mut remaining = MAX_HASH_BYTES;
  let count = visit_files(root, |path, relative| {
    field_path(hasher, relative);
    hash_file(path, hasher, &mut remaining)
  })?;
  hasher.update(count.to_le_bytes());
  Ok(())
}

fn visit_files(
  root: &Path,
  mut visit: impl FnMut(&Path, &Path) -> io::Result<()>,
) -> io::Result<usize> {
  let mut stack = vec![root.to_path_buf()];
  let mut entries = 0;
  let mut files = 0;
  let mut bytes = 0;
  while let Some(dir) = stack.pop() {
    let mut children = Vec::new();
    for entry in std::fs::read_dir(&dir)? {
      let entry = entry?;
      entries += 1;
      let path = entry.path();
      bytes += path.as_os_str().len() as u64;
      if entries > MAX_ENTRIES || bytes > MAX_GIT_BYTES {
        return Err(io::Error::other(format!("verification workspace exceeds {MAX_ENTRIES} entries or {MAX_GIT_BYTES} path bytes; narrow the workspace")));
      }
      children.push(path);
    }
    children.sort_unstable();
    for path in children.into_iter().rev() {
      if path.symlink_metadata()?.is_dir() {
        if !path
          .file_name()
          .is_some_and(|name| SKIPPED_DIRS.iter().any(|skip| name == *skip))
        {
          stack.push(path);
        }
      } else {
        files += 1;
        if files > MAX_FILES {
          return Err(too_many_files());
        }
        visit(&path, path.strip_prefix(root).unwrap_or(&path))?;
      }
    }
  }
  Ok(files)
}

pub(super) fn regular_file(path: &Path) -> io::Result<std::fs::File> {
  open_regular(path, &path.symlink_metadata()?)
}

fn open_regular(path: &Path, meta: &std::fs::Metadata) -> io::Result<std::fs::File> {
  let invalid = || io::Error::other(format!("{} is not a regular file", path.display()));
  if !meta.is_file() {
    return Err(invalid());
  }
  let mut options = std::fs::File::options();
  options.read(true);
  #[cfg(unix)]
  {
    use std::os::unix::fs::OpenOptionsExt;
    options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
  }
  let file = options.open(path)?;
  if !file.metadata()?.is_file() {
    return Err(invalid());
  }
  Ok(file)
}

fn preview(path: &Path, left: usize) -> io::Result<String> {
  let file = regular_file(path)?;
  let size = file.metadata()?.len();
  let mut bytes = Vec::new();
  file.take(4 * left as u64 + 1).read_to_end(&mut bytes)?;
  if bytes.contains(&0) {
    return Ok(format!("(binary, {size} bytes)"));
  }
  Ok(super::evidence::cut(&String::from_utf8_lossy(&bytes), left))
}

pub(crate) async fn workspace_files(cwd: &Path, max_chars: usize) -> SessionResult<String> {
  let cwd = cwd.to_path_buf();
  tokio::task::spawn_blocking(move || files_blocking(&cwd, max_chars))
    .await
    .map_err(SessionError::other)?
    .map_err(SessionError::other)
}

fn files_blocking(cwd: &Path, max_chars: usize) -> io::Result<String> {
  let (title, root, paths) = if let Some(top) = git_toplevel(cwd)? {
    let listed = git(&top, &["ls-files", "--others", "--exclude-standard", "-z"])?;
    let paths: Vec<_> = listed
      .split(|byte| *byte == 0)
      .filter(|path| !path.is_empty())
      .take(MAX_FILES + 1)
      .map(|path| join_git_path(Path::new(""), path))
      .collect();
    if paths.len() > MAX_FILES {
      return Err(too_many_files());
    }
    ("Files git does not track yet", top, paths)
  } else {
    let mut paths = Vec::new();
    visit_files(cwd, |_, relative| {
      paths.push(relative.to_path_buf());
      Ok(())
    })?;
    paths.sort_unstable_by(|a, b| a.as_os_str().cmp(b.as_os_str()));
    ("Files of the workspace", cwd.to_path_buf(), paths)
  };
  if paths.is_empty() {
    return Ok(format!("{title}: none."));
  }
  let mut text = format!("{title}:");
  for path in paths {
    let left = max_chars.saturating_sub(text.chars().count());
    if left == 0 {
      text.push_str("\n... [more files not shown]");
      break;
    }
    let shown = preview(&root.join(&path), left).unwrap_or_else(|_| "[not shown]".to_owned());
    let _ = write!(text, "\n\n--- {}\n{shown}", path.display());
  }
  Ok(text)
}

pub(super) struct Preview {
  text: String,
  remaining: Option<usize>,
}

impl Preview {
  pub(super) fn new(max: usize) -> Self {
    Self {
      text: String::new(),
      remaining: Some(max),
    }
  }

  pub(super) fn append(&mut self, text: &str) {
    let Some(left) = self.remaining else {
      return;
    };
    if let Some((end, _)) = text.char_indices().nth(left) {
      self.text.push_str(&text[..end]);
      self.text.push_str("\n... [truncated]");
      self.remaining = None;
    } else {
      self.text.push_str(text);
      self.remaining = Some(left - text.chars().count());
    }
  }

  pub(super) fn finish(self) -> String {
    self.text
  }
}

fn user_text(content: &UserContent, max_chars: usize) -> String {
  let mut text = Preview::new(max_chars);
  match content {
    UserContent::Text(body) => text.append(body),
    UserContent::Blocks(blocks) => {
      for (index, block) in blocks.iter().enumerate() {
        if index > 0 {
          text.append("\n");
        }
        text.append(if let UserContentBlock::Text(text) = block {
          &text.text
        } else {
          "[image]"
        });
        if text.remaining.is_none() {
          break;
        }
      }
    }
  }
  text.finish()
}

pub(crate) async fn user_messages(
  conversation: &Conversation,
  max_chars: usize,
  cx: &Context,
) -> SessionResult<Vec<String>> {
  const MAX_MESSAGE_BYTES: usize = 4 << 20;
  let mut remaining = MAX_MESSAGE_BYTES;
  let mut messages = Vec::new();
  let mut pages = conversation.entry_pages(
    ConversationEntryQuery {
      order: Some(ScanOrder::Ascending),
      ..ConversationEntryQuery::default()
    },
    PAGE,
    cx,
  );
  while let Some(entries) = pages.next_page().await? {
    for entry in entries.iter().filter(|entry| is_users(entry)) {
      let Some(Message::User(message)) = entry.model.as_ref().and_then(|model| model.first())
      else {
        continue;
      };
      let text = user_text(&message.content, max_chars);
      remaining = remaining.checked_sub(text.len() + std::mem::size_of::<String>()).ok_or_else(||
        SessionError::error(format!("user messages exceed {MAX_MESSAGE_BYTES} bytes for verification; start a new conversation")))?;
      messages.push(text);
    }
  }
  Ok(messages)
}

#[cfg(test)]
#[path = "workspace_tests.rs"]
mod tests;
