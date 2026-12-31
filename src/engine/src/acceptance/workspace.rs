use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::Stdio;

use eukhe_chord::context::Context;
use eukhe_durable::entries::{TOOL_RESULT_ENTRY, USER_ENTRY};
use eukhe_durable::harness::{Conversation, ConversationEntryQuery};
use eukhe_durable::session::SessionResult;
use eukhe_durable::types::{EntryRecord, ScanOrder};
use eukhe_types::input_origin::InputOrigin;
use eukhe_types::pi_ai::{Message, UserContent, UserContentBlock};
use sha2::{Digest, Sha256};

use crate::orchestration::agent_messaging::AGENT_MESSAGE_CUSTOM_TYPE;
use crate::storage::entries::{CustomEntryData, BASH_ENTRY, CUSTOM_ENTRY};

const PAGE: usize = 64;
const MAX_HASHED_FILE: u64 = 4 << 20;
const MAX_FILES: usize = 20_000;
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

/// # Errors
pub(crate) async fn state_parts(
  conversation: &Conversation,
  workspace: Option<&Path>,
  cx: &Context,
) -> SessionResult<StateParts> {
  let marks = marks(conversation, cx).await?;
  let print = if let Some(cwd) = workspace {
    Some(fingerprint(cwd).await)
  } else {
    None
  };
  Ok(StateParts { marks, print })
}

pub(crate) async fn fingerprint(cwd: &Path) -> [u8; 32] {
  let cwd = cwd.to_path_buf();
  tokio::task::spawn_blocking(move || fingerprint_blocking(&cwd))
    .await
    .unwrap_or([0; 32])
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

pub(crate) fn git(dir: &Path, args: &[&str]) -> Option<Vec<u8>> {
  if !may_have_repository(dir) {
    return None;
  }
  let output = crate::storage::workspace_snapshot::git::git_command(args, dir)
    .into_std()
    .env("GIT_OPTIONAL_LOCKS", "0")
    .stdin(Stdio::null())
    .stderr(Stdio::null())
    .output()
    .ok()?;
  output.status.success().then_some(output.stdout)
}

fn git_toplevel(dir: &Path) -> Option<PathBuf> {
  git(dir, &["rev-parse", "--show-toplevel"])
    .map(|top| PathBuf::from(String::from_utf8_lossy(&top).trim_end_matches('\n')))
}

pub(crate) const EMPTY_TREE: &str = "4b825dc642cb6eb9a060e54bf8d69288fbee4904";

pub(crate) async fn committed_work(cwd: &Path, baseline: Option<String>) -> Option<String> {
  let cwd = cwd.to_path_buf();
  tokio::task::spawn_blocking(move || committed_blocking(&cwd, baseline.as_deref()))
    .await
    .ok()
    .flatten()
}

fn committed_blocking(cwd: &Path, baseline: Option<&str>) -> Option<String> {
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
    return None;
  }
  let base = baseline.unwrap_or(EMPTY_TREE);
  let diff = git(
    cwd,
    &["diff", "--no-color", "--no-ext-diff", base, "HEAD", "--"],
  )?;
  Some(format!(
        "Commits since the checks were set (`git log --stat`):\n{}\n\nTheir changes (`git diff` from the commit the checks were set on to `HEAD`):\n{}",
        String::from_utf8_lossy(&log).trim_end(),
        String::from_utf8_lossy(&diff).trim_end()
    ))
}

fn fingerprint_blocking(cwd: &Path) -> [u8; 32] {
  let mut hasher = Sha256::new();
  if let Some(top) = git_toplevel(cwd) {
    hasher.update(b"git\0");
    hash_git(&top, &mut hasher);
  } else {
    hasher.update(b"dir\0");
    hash_dir(cwd, &mut hasher);
  }
  let mut print = [0_u8; 32];
  print.copy_from_slice(&hasher.finalize());
  print
}

fn field(hasher: &mut Sha256, bytes: &[u8]) {
  hasher.update((bytes.len() as u64).to_le_bytes());
  hasher.update(bytes);
}

fn hash_git(top: &Path, hasher: &mut Sha256) {
  for args in [
    &["rev-parse", "--verify", "--quiet", "HEAD"][..],
    &[
      "diff",
      "--cached",
      "--binary",
      "--no-ext-diff",
      "--no-color",
    ][..],
    &["diff", "--binary", "--no-ext-diff", "--no-color"][..],
  ] {
    field(hasher, &git(top, args).unwrap_or_default());
  }
  let untracked =
    git(top, &["ls-files", "--others", "--exclude-standard", "-z"]).unwrap_or_default();
  let mut count = 0_usize;
  for path in untracked
    .split(|byte| *byte == 0)
    .filter(|path| !path.is_empty())
  {
    count += 1;
    if count > MAX_FILES {
      break;
    }
    field(hasher, path);
    hash_file(&join_git_path(top, path), hasher);
  }
  hasher.update(count.to_le_bytes());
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

fn hash_file(path: &Path, hasher: &mut Sha256) {
  let Ok(meta) = std::fs::symlink_metadata(path) else {
    field(hasher, b"gone");
    return;
  };
  if meta.is_file() && meta.len() <= MAX_HASHED_FILE {
    if let Ok(digest) = crate::storage::workspace_snapshot::file_digest(path, 64 * 1024) {
      field(hasher, &digest);
    } else {
      field(hasher, b"unreadable");
    }
  } else {
    hash_meta(&meta, hasher);
  }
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

pub(super) fn sources(cwd: &Path, baseline: Option<&str>) -> Sources {
  let mut files = Sources::new();
  let mut observe = |path: &Path, relative: &Path| {
    let Some(name) = relative.to_str().filter(|name| source(name)) else {
      return;
    };
    let mut digest = Sha256::new();
    hash_file(path, &mut digest);
    files.insert(name.to_owned(), format!("{:x}", digest.finalize()));
  };
  let tracked = git(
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
  );
  if let Some(paths) = tracked {
    let untracked =
      git(cwd, &["ls-files", "--others", "--exclude-standard", "-z"]).unwrap_or_default();
    for path in [paths, untracked]
      .iter()
      .flat_map(|out| out.split(|byte| *byte == 0))
      .filter(|path| !path.is_empty())
      .take(MAX_FILES)
    {
      let relative = join_git_path(Path::new(""), path);
      observe(&cwd.join(&relative), &relative);
    }
  } else {
    let mut count = 0;
    visit_files(cwd, |path, relative| {
      count += 1;
      if count > MAX_FILES {
        return std::ops::ControlFlow::Break(());
      }
      observe(path, relative);
      std::ops::ControlFlow::Continue(())
    });
  }
  files
}

pub(super) fn source_changes(
  cwd: &Path,
  before: &Sources,
  baseline: Option<&str>,
) -> Option<String> {
  let after = sources(cwd, baseline);
  if &after == before {
    return None;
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
          && meta.len() <= MAX_HASHED_FILE
          && file.canonicalize().is_ok_and(|real| real.starts_with(cwd)) =>
      {
        match std::fs::read_to_string(file) {
          Ok(content) => changes.push_str(&super::evidence::cut(&content, left)),
          Err(_) => changes.push_str("[unreadable]"),
        }
      }
      Err(error) if error.kind() == std::io::ErrorKind::NotFound => changes.push_str("[removed]"),
      _ => changes.push_str("[not shown]"),
    }
  }
  Some(changes)
}

fn hash_dir(root: &Path, hasher: &mut Sha256) {
  let mut count = 0_usize;
  visit_files(root, |path, relative| {
    count += 1;
    if count > MAX_FILES {
      return std::ops::ControlFlow::Break(());
    }
    field_path(hasher, relative);
    hash_file(path, hasher);
    std::ops::ControlFlow::Continue(())
  });
  hasher.update(count.to_le_bytes());
}

fn visit_files(root: &Path, mut visit: impl FnMut(&Path, &Path) -> std::ops::ControlFlow<()>) {
  let mut stack = vec![root.to_path_buf()];
  while let Some(dir) = stack.pop() {
    let Ok(read) = std::fs::read_dir(&dir) else {
      continue;
    };
    let mut children: Vec<_> = read.filter_map(Result::ok).collect();
    children.sort_by_key(std::fs::DirEntry::file_name);
    for child in children.into_iter().rev() {
      let Ok(meta) = child.metadata() else {
        continue;
      };
      let path = child.path();
      if meta.is_dir() {
        if !SKIPPED_DIRS.iter().any(|skip| child.file_name() == *skip) {
          stack.push(path);
        }
        continue;
      }
      if visit(&path, path.strip_prefix(root).unwrap_or(&path)).is_break() {
        return;
      }
    }
  }
}

pub(crate) async fn workspace_files(cwd: &Path, max_chars: usize) -> Option<String> {
  let cwd = cwd.to_path_buf();
  tokio::task::spawn_blocking(move || files_blocking(&cwd, max_chars))
    .await
    .ok()
    .flatten()
}

fn files_blocking(cwd: &Path, max_chars: usize) -> Option<String> {
  let (title, root, paths) = if let Some(top) = git_toplevel(cwd) {
    let listed = git(&top, &["ls-files", "--others", "--exclude-standard", "-z"])?;
    let paths: Vec<String> = listed
      .split(|byte| *byte == 0)
      .filter(|path| !path.is_empty())
      .take(MAX_FILES)
      .map(|path| String::from_utf8_lossy(path).into_owned())
      .collect();
    ("Files git does not track yet", top, paths)
  } else {
    std::fs::read_dir(cwd).ok()?;
    ("Files of the workspace", cwd.to_path_buf(), list_dir(cwd))
  };
  if paths.is_empty() {
    return Some(format!("{title}: none."));
  }
  let mut text = format!("{title}:");
  for path in paths {
    if text.chars().count() >= max_chars {
      text.push_str("\n... [more files not shown]");
      break;
    }
    let bytes = std::fs::read(root.join(&path)).unwrap_or_default();
    if bytes.contains(&0) {
      let _ = write!(text, "\n\n--- {path} (binary, {} bytes)", bytes.len());
      continue;
    }
    let body = String::from_utf8_lossy(&bytes);
    let left = max_chars.saturating_sub(text.chars().count());
    let shown = super::evidence::cut(&body, left);
    let _ = write!(text, "\n\n--- {path}\n{shown}");
  }
  Some(text)
}

fn list_dir(root: &Path) -> Vec<String> {
  let mut found = Vec::new();
  visit_files(root, |_, relative| {
    if found.len() < MAX_FILES {
      found.push(relative.to_string_lossy().into_owned());
    }
    std::ops::ControlFlow::Continue(())
  });
  found.sort();
  found
}

fn user_text(content: &UserContent) -> String {
  match content {
    UserContent::Text(text) => text.clone(),
    UserContent::Blocks(blocks) => blocks
      .iter()
      .map(|block| {
        if let UserContentBlock::Text(text) = block {
          text.text.to_string()
        } else {
          "[image]".to_owned()
        }
      })
      .collect::<Vec<_>>()
      .join("\n"),
  }
}

/// # Errors
pub(crate) async fn user_messages(
  conversation: &Conversation,
  max_chars: usize,
  cx: &Context,
) -> SessionResult<Vec<String>> {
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
      let text = user_text(&message.content);
      messages.push(if text.chars().count() > max_chars {
        let prefix: String = text.chars().take(max_chars).collect();
        format!("{prefix}\n... [truncated]")
      } else {
        text
      });
    }
  }
  Ok(messages)
}

#[cfg(test)]
#[path = "workspace_tests.rs"]
mod tests;
