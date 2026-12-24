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
  let name: String = session_id
    .chars()
    .map(|c| {
      if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') {
        c
      } else {
        '_'
      }
    })
    .collect();
  let name = if name.is_empty() || name.chars().all(|c| c == '.') {
    format!("_{name}")
  } else {
    name
  };
  chat_dir(agent_dir).join("sessions").join(name)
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
mod tests {
  use super::*;

  #[test]
  fn cap_keeps_head_and_tail_within_the_cap() {
    let text = format!("{}{}{}", "a".repeat(CAP), "b".repeat(10), "c".repeat(CAP));
    let capped = cap_text(&text);
    assert_eq!(
      (capped.chars().count(), capped, cap_text("short")),
      (
        CAP,
        format!(
          "{}\n[... 30042 characters cut ...]\n{}",
          "a".repeat(14_984),
          "c".repeat(14_984)
        ),
        "short".to_string()
      )
    );
  }

  #[test]
  fn cap_counts_characters_not_bytes() {
    let within = "é".repeat(CAP);
    let over = "é".repeat(CAP + 2);
    assert_eq!(
      (cap_text(&within), cap_text(&over)),
      (
        within,
        format!(
          "{}\n[... 31 characters cut ...]\n{}",
          "é".repeat(14_985),
          "é".repeat(14_986)
        )
      )
    );
  }

  #[test]
  fn long_texts_split_into_messages_without_losing_anything() {
    let first = format!("{}\n", "a".repeat(CAP - 10));
    let second = "é".repeat(CAP + 5);
    let text = format!("{first}{second}");
    assert_eq!(
      (split_text(&text), split_text("short")),
      (
        vec![first, "é".repeat(CAP), "é".repeat(5)],
        vec!["short".to_string()]
      )
    );
  }

  #[test]
  fn old_talk_lines_read_as_eukhe() {
    let old: Kind = serde_json::from_str("\"talk\"").unwrap();
    assert_eq!(
      (old, serde_json::to_string(&old).unwrap()),
      (Kind::Eukhe, "\"eukhe\"".to_string())
    );
  }
}
