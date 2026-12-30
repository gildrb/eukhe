mod browse;
mod chat;
mod compactor;
mod import;
mod prompts;
mod saved;
mod service;
mod store;
mod summarizer;
mod tree;
mod view;

use std::time::Duration;

pub use browse::{read_view, write_browse_page, BrowseSummary, ReadView};
pub use compactor::{ResponseStarted, Summarizer, SummarizerFuture};
pub use import::{import_sessions, ImportReport};
pub use prompts::{
  main_system_layer, memory_system_layer, subagent_system_layer, worker_system_layer, AGENT_NAME,
  DATE_TOOL_DESCRIPTION, ZOOM_TOOL_DESCRIPTION,
};
pub use service::{KeyedAppend, Memory, MemoryStatus, MemoryUpdates, RenderedView, Zoomed};
pub use summarizer::{configured_memory_model, SettingsSummarizer};

pub const NODE: usize = 512;
pub const VIEW_CEILING: usize = 128_000;
pub const VIEW_FLOOR: usize = 64_000;
pub const COMPACTION_CEILING: usize = 32_000;
pub const COMPACTION_FLOOR: usize = 16_000;
pub const BLOCK: usize = 4;
pub const JOBS: usize = 8;
pub const TRIES: usize = 1;
pub const FAILURES: u32 = 3;
pub const CALL_DEADLINE: Duration = Duration::from_secs(600);
pub const RETRY: Duration = Duration::from_secs(10);
pub const SETTLE_TIMEOUT: Duration = Duration::from_secs(20);
pub const CLOSE_TIMEOUT: Duration = Duration::from_secs(15);
pub const CAP: usize = 30_000;
pub const PLACEHOLDER: &str = "(not summarized yet: zoom it)";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MemoryRole {
  Root,
  Subagent,
}

#[must_use]
pub fn chat_dir(agent_dir: &std::path::Path) -> std::path::PathBuf {
  agent_dir.join("chat")
}

#[must_use]
pub fn session_chat_dir(agent_dir: &std::path::Path, session_id: &str) -> std::path::PathBuf {
  use sha2::Digest as _;
  let sessions = chat_dir(agent_dir).join("sessions");
  if session_id.len() <= 128
    && session_id.bytes().any(|b| b != b'.')
    && session_id
      .bytes()
      .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'.' | b'-'))
  {
    return sessions.join(session_id);
  }
  // The old lossy encoding could never emit '~', including for a literal underscore.
  sessions.join(format!(
    "~{:x}",
    sha2::Sha256::digest(session_id.as_bytes())
  ))
}

#[must_use]
pub fn is_chat_lock(agent_dir: &std::path::Path, path: &std::path::Path) -> bool {
  let chat = chat_dir(agent_dir);
  path == chat.join("lock")
    || (path.file_name() == Some(std::ffi::OsStr::new("lock"))
      && path
        .parent()
        .and_then(std::path::Path::parent)
        .is_some_and(|sessions| sessions == chat.join("sessions")))
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub struct AppendKey {
  pub scope: String,
  pub seq: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
  User,
  #[serde(alias = "talk")]
  Eukhe,
  Tool,
  Echo,
  Work,
  Note,
}

impl Kind {
  #[must_use]
  pub fn as_str(self) -> &'static str {
    match self {
      Kind::User => "user",
      Kind::Eukhe => "eukhe",
      Kind::Tool => "tool",
      Kind::Echo => "echo",
      Kind::Work => "work",
      Kind::Note => "note",
    }
  }
}

impl std::fmt::Display for Kind {
  fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    formatter.write_str(self.as_str())
  }
}

#[must_use]
pub fn labeled(kind: Kind, text: &str) -> String {
  format!("{kind}: {text}")
}

pub(crate) fn cut(text: &str) -> &str {
  &text[..text.floor_char_boundary(NODE)]
}

#[must_use]
pub fn cap_text(text: &str) -> String {
  let total = text.chars().count();
  if total <= CAP {
    return text.to_string();
  }
  let marker = |cut: usize| format!("\n[... {cut} characters cut ...]\n");
  let mut cut = total - CAP;
  let keep = loop {
    let keep = CAP - marker(cut).chars().count();
    if total - keep == cut {
      break keep;
    }
    cut = total - keep;
  };
  let head = keep / 2;
  let head_end = text
    .char_indices()
    .nth(head)
    .map_or(text.len(), |(at, _)| at);
  let tail_start = text
    .char_indices()
    .nth(head + cut)
    .map_or(text.len(), |(at, _)| at);
  format!(
    "{}{}{}",
    &text[..head_end],
    marker(cut),
    &text[tail_start..]
  )
}

#[must_use]
pub fn split_text(text: &str) -> Vec<String> {
  text_pieces(text).map(str::to_owned).collect()
}

pub(crate) fn text_pieces(text: &str) -> impl Iterator<Item = &str> {
  let mut remaining = Some(text);
  std::iter::from_fn(move || {
    let rest = remaining.take()?;
    let Some((limit, _)) = rest.char_indices().nth(CAP) else {
      return Some(rest);
    };
    let window = &rest[..limit];
    let half = window
      .char_indices()
      .nth(CAP / 2)
      .map_or(limit, |(at, _)| at);
    let end = window
      .rfind('\n')
      .filter(|at| *at >= half)
      .map_or(limit, |at| at + 1);
    remaining = Some(&rest[end..]);
    Some(&rest[..end])
  })
}

#[cfg(test)]
#[path = "memory_tests.rs"]
mod tests;
