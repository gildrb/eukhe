use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use eukhe_chord::context::Context;
use eukhe_durable::entries::{TOOL_RESULT_ENTRY, USER_ENTRY};
use eukhe_durable::harness::{Conversation, ConversationEntryQuery};
use eukhe_durable::session::SessionResult;
use eukhe_durable::types::{EntryRecord, ScanOrder};
use eukhe_types::input_origin::InputOrigin;
use eukhe_types::pi_ai::{Message, UserContent, UserContentBlock};
use sha2::{Digest, Sha256};

use crate::agent_messaging::AGENT_MESSAGE_CUSTOM_TYPE;
use crate::durable::entries::{CustomEntryData, BASH_ENTRY, CUSTOM_ENTRY};

/// How many entries one read of the conversation takes.
const PAGE: usize = 64;
/// The largest untracked file whose bytes the fingerprint reads; a larger
/// one counts by its size and modification time.
const MAX_HASHED_FILE: u64 = 4 << 20;
/// The most files one fingerprint visits; past it the count stands in.
const MAX_FILES: usize = 20_000;
/// The largest state: a wire `Nat` has at most 14 digits.
const MAX_STATE: u64 = 99_999_999_999_999;
/// Directories a non-git walk skips: build output and dependency stores
/// the worker's checks rewrite.
const SKIPPED_DIRS: &[&str] = &[".git", "target", "node_modules", "__pycache__", ".venv"];

/// The conversation's newest effect and newest message of the user.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Marks {
  effect: u64,
  user: u64,
}

fn is_effect(entry: &EntryRecord) -> bool {
  entry.kind == TOOL_RESULT_ENTRY.kind() || entry.kind == BASH_ENTRY.kind()
}

/// Whether `entry` holds the words of the task's owner: a message the user
/// wrote (not a continuation the harness or a director added), or
/// in a child, a message of its parent (its task, the user's words relayed
/// by main).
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

/// Whether the custom `entry` is a message its parent sent this child.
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

/// The newest effect and the newest user message of `conversation` (0 for
/// none).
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

/// What a state is made of: the conversation's newest effect and newest
/// user message, and the workspace's fingerprint when there is one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct StateParts {
  marks: Marks,
  print: Option<[u8; 32]>,
}

impl StateParts {
  /// The state: a number from 1 to 99999999999999 that changes with the
  /// newest effect, the newest user message and the workspace; 0 while
  /// there is none of them (no effect, no user message, no workspace),
  /// the state of a conversation that never had an acceptance or a turn.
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

  /// Whether these parts, read after `earlier`, differ from it in the
  /// workspace alone: no new effect, no new message of the user.
  pub(crate) fn moved_in_workspace_only(&self, earlier: &Self) -> bool {
    self.marks == earlier.marks
  }
}

/// What the state of `conversation` is made of now, with `workspace`
/// fingerprinted when given ([`StateParts::state`]).
///
/// # Errors
///
/// Read failures.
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

/// The fingerprint of the workspace at `cwd`.
pub(crate) async fn fingerprint(cwd: &Path) -> [u8; 32] {
  let cwd = cwd.to_path_buf();
  // A panicked walk fingerprints as nothing: the state still moves with
  // the conversation.
  tokio::task::spawn_blocking(move || fingerprint_blocking(&cwd))
    .await
    .unwrap_or([0; 32])
}

/// `git <args>` in `dir`, its stdout when it succeeds. No optional lock is
/// taken, so a concurrent git of the worker never meets a held index.
pub(crate) fn git(dir: &Path, args: &[&str]) -> Option<Vec<u8>> {
  let output = Command::new("git")
    .args(args)
    .current_dir(dir)
    .env("GIT_OPTIONAL_LOCKS", "0")
    .stdin(Stdio::null())
    .stderr(Stdio::null())
    .output()
    .ok()?;
  output.status.success().then_some(output.stdout)
}

/// The top of the git workspace containing `dir`, when it is one: the
/// `git rev-parse --show-toplevel` output decoded to a path. `None` outside
/// a git repository.
fn git_toplevel(dir: &Path) -> Option<PathBuf> {
  git(dir, &["rev-parse", "--show-toplevel"])
    .map(|top| PathBuf::from(String::from_utf8_lossy(&top).trim_end_matches('\n')))
}

/// git's empty tree: the baseline of a repository with no commit yet.
pub(crate) const EMPTY_TREE: &str = "4b825dc642cb6eb9a060e54bf8d69288fbee4904";

/// What the task committed: the commits from `baseline` (the commit the
/// workspace held when the checks were set; every commit when `None`) to
/// `HEAD`, each with its message and files, then their diff. `None`
/// outside a git repository, before its first commit, and when nothing was
/// committed since.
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

/// One field of the fingerprint: its length, then its bytes.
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
    hash_file(&top.join(String::from_utf8_lossy(path).as_ref()), hasher);
  }
  hasher.update(count.to_le_bytes());
}

/// A file's bytes when small, else its size and modification time.
fn hash_file(path: &Path, hasher: &mut Sha256) {
  let Ok(meta) = std::fs::symlink_metadata(path) else {
    field(hasher, b"gone");
    return;
  };
  if meta.is_file() && meta.len() <= MAX_HASHED_FILE {
    if let Ok(bytes) = std::fs::read(path) {
      field(hasher, &Sha256::digest(&bytes));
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

fn hash_dir(root: &Path, hasher: &mut Sha256) {
  let mut count = 0_usize;
  visit_files(root, |path, relative| {
    count += 1;
    if count > MAX_FILES {
      return std::ops::ControlFlow::Break(());
    }
    field(hasher, relative.to_string_lossy().as_bytes());
    hash_file(path, hasher);
    std::ops::ControlFlow::Continue(())
  });
  hasher.update(count.to_le_bytes());
}

/// Visit each file with its full and relative paths, in fingerprint order.
/// The fingerprint stops at the first file over its cap; the listing keeps
/// walking and sorts the paths it kept.
fn visit_files(root: &Path, mut visit: impl FnMut(&Path, &Path) -> std::ops::ControlFlow<()>) {
  let mut stack = vec![root.to_path_buf()];
  while let Some(dir) = stack.pop() {
    let Ok(read) = std::fs::read_dir(&dir) else {
      continue;
    };
    let mut children: Vec<_> = read.filter_map(Result::ok).collect();
    children.sort_by_key(std::fs::DirEntry::file_name);
    // Pushed in reverse so the walk visits them in path order.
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

/// The files a judge reads besides git's diff, each with its text: in a
/// git workspace the untracked files that are not ignored (a diff never
/// shows them), elsewhere every file under `cwd` (build output and
/// dependency stores skipped). Cut to `max_chars` in all; a binary file
/// shows its size only. `None` when `cwd` cannot be read.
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

/// The files under `root`, relative, in path order (no symlink followed;
/// [`SKIPPED_DIRS`] skipped), at most [`MAX_FILES`].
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

/// The text of a user message: its text blocks; an image stands as
/// `[image]`.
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

/// The messages the user wrote in `conversation` (in a child: its parent's
/// messages), oldest first, each cut to `max_chars`: what the intent judge
/// reads. Continuations the harness or a director added are not
/// the owner's and never enter.
///
/// # Errors
///
/// Read failures.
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
