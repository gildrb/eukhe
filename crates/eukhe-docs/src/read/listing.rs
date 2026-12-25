use std::collections::HashMap;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::notice::{Notice, NoticeKind, Omitted, Unit};

/// Maximum directory depth rendered below the root.
const MAX_DEPTH: usize = 2;
/// Maximum retained children for each non-root directory.
const CHILD_LIMIT: usize = 12;
/// Directory names the walk never enters or lists (omp `skip_git`,
/// `skip_node_modules`).
const SKIPPED_NAMES: [&str; 2] = [".git", "node_modules"];

/// One entry under a listed directory.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DirEntry {
  /// Slash-separated path relative to the listed directory; one segment at
  /// depth 1, two at depth 2.
  pub relative_path: String,
  pub is_dir: bool,
  /// File size in bytes; `None` for directories.
  pub size: Option<u64>,
  /// Modification time in milliseconds since the Unix epoch, when known.
  pub modified_ms: Option<u64>,
}

/// Walk `directory` to [`MAX_DEPTH`] in path order: hidden entries
/// included, ignore files not consulted, symlinks not followed.
pub(super) fn list(directory: &Path) -> std::io::Result<Vec<DirEntry>> {
  let mut entries = Vec::new();
  walk(directory, "", 1, &mut entries)?;
  Ok(entries)
}

fn walk(
  directory: &Path,
  prefix: &str,
  depth: usize,
  out: &mut Vec<DirEntry>,
) -> std::io::Result<()> {
  let mut children = Vec::new();
  for entry in std::fs::read_dir(directory)? {
    let entry = entry?;
    let name = entry.file_name().to_string_lossy().into_owned();
    if SKIPPED_NAMES.contains(&name.as_str()) {
      continue;
    }
    children.push((name, entry));
  }
  children.sort_by(|(a, _), (b, _)| a.cmp(b));
  for (name, entry) in children {
    let metadata = entry.metadata()?;
    let is_dir = metadata.is_dir();
    let relative_path = if prefix.is_empty() {
      name
    } else {
      format!("{prefix}/{name}")
    };
    let modified_ms = metadata
      .modified()
      .ok()
      .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
      .and_then(|elapsed| u64::try_from(elapsed.as_millis()).ok());
    out.push(DirEntry {
      relative_path: relative_path.clone(),
      is_dir,
      size: (!is_dir).then_some(metadata.len()),
      modified_ms,
    });
    if is_dir && depth < MAX_DEPTH {
      walk(&entry.path(), &relative_path, depth + 1, out)?;
    }
  }
  Ok(())
}

/// Milliseconds since the Unix epoch now.
pub(super) fn now_ms() -> u64 {
  SystemTime::now()
    .duration_since(UNIX_EPOCH)
    .ok()
    .and_then(|elapsed| u64::try_from(elapsed.as_millis()).ok())
    .unwrap_or(0)
}

/// A rendered listing and its notices.
pub(super) struct Rendered {
  pub(super) text: String,
  pub(super) diags: Vec<Notice>,
}

#[derive(Clone, Copy)]
struct EntryRef<'a> {
  entry: &'a DirEntry,
  name: &'a str,
  depth: usize,
}

struct Row {
  label: String,
  size: Option<String>,
  age: Option<String>,
}

type Children<'a> = HashMap<&'a str, Vec<EntryRef<'a>>>;

/// Render `entries` as omp's tree. `now_ms` dates the age column; `offset`
/// (one-based) and `limit` slice the rendered rows.
pub(super) fn render(
  entries: &[DirEntry],
  now_ms: u64,
  offset: Option<usize>,
  limit: Option<usize>,
) -> Rendered {
  let mut by_parent: Children<'_> = HashMap::new();
  for entry in entries {
    let path = entry.relative_path.trim_matches('/');
    if path.is_empty() {
      continue;
    }
    let depth = path.bytes().filter(|byte| *byte == b'/').count() + 1;
    if depth > MAX_DEPTH {
      continue;
    }
    let (parent, name) = path.rsplit_once('/').unwrap_or(("", path));
    by_parent
      .entry(parent)
      .or_default()
      .push(EntryRef { entry, name, depth });
  }
  for children in by_parent.values_mut() {
    children.sort_unstable_by(|a, b| a.name.cmp(b.name));
  }
  let mut rows = vec![Row {
    label: ".".to_owned(),
    size: None,
    age: None,
  }];
  let mut diags = Vec::new();
  render_children("", 0, &by_parent, now_ms, &mut rows, &mut diags);
  let base = if rows.len() <= 1 {
    "(empty directory)".to_owned()
  } else {
    format_rows(&rows)
  };
  if offset.is_none() && limit.is_none() {
    return Rendered { text: base, diags };
  }
  let all_lines: Vec<&str> = base.split('\n').collect();
  let total_lines = all_lines.len();
  let start = offset.unwrap_or(1).saturating_sub(1);
  if start >= total_lines {
    diags.push(super::beyond("listing", total_lines, start + 1));
    return Rendered {
      text: String::new(),
      diags,
    };
  }
  let end = limit.map_or(total_lines, |count| {
    start.saturating_add(count).min(total_lines)
  });
  let text = all_lines[start..end].join("\n");
  if end < total_lines {
    let count = u64::try_from(total_lines - end).unwrap_or(u64::MAX);
    diags.push(super::remaining("listing", count, end + 1));
  }
  Rendered { text, diags }
}

fn render_children(
  parent: &str,
  parent_depth: usize,
  by_parent: &Children<'_>,
  now_ms: u64,
  rows: &mut Vec<Row>,
  diags: &mut Vec<Notice>,
) {
  let Some(all) = by_parent.get(parent) else {
    return;
  };
  let retained = if parent_depth > 0 {
    all.len().min(CHILD_LIMIT)
  } else {
    all.len()
  };
  for child in &all[..retained] {
    render_entry(*child, by_parent, now_ms, rows, diags);
  }
  if retained == all.len() {
    return;
  }
  let omitted = all.len() - retained;
  diags.push(Notice {
    omitted: Some(Omitted {
      count: u64::try_from(omitted).unwrap_or(u64::MAX),
      unit: Unit::Entries,
    }),
    ..Notice::info(
      NoticeKind::LimitReached,
      format!("{omitted} directory entries omitted."),
    )
  });
}

fn render_entry(
  node: EntryRef<'_>,
  by_parent: &Children<'_>,
  now_ms: u64,
  rows: &mut Vec<Row>,
  diags: &mut Vec<Notice>,
) {
  let suffix = if node.entry.is_dir { "/" } else { "" };
  rows.push(Row {
    label: format!("{}- {}{suffix}", "  ".repeat(node.depth), node.name),
    size: node.entry.size.map(crate::text::format_bytes),
    age: format_age(now_ms.saturating_sub(node.entry.modified_ms.unwrap_or(0)) / 1_000),
  });
  if !node.entry.is_dir || node.depth >= MAX_DEPTH {
    return;
  }
  let child_path = node.entry.relative_path.trim_matches('/');
  render_children(child_path, node.depth, by_parent, now_ms, rows, diags);
}

/// Align the size and age columns after the widest label. omp measures
/// display width; eukhe counts chars.
fn format_rows(rows: &[Row]) -> String {
  let width = |label: &str| label.chars().count();
  let max_label = rows.iter().map(|row| width(&row.label)).max().unwrap_or(0);
  let mut out = String::new();
  for (index, row) in rows.iter().enumerate() {
    if index > 0 {
      out.push('\n');
    }
    out.push_str(&row.label);
    let Some(age) = &row.age else {
      continue;
    };
    out.extend(std::iter::repeat_n(' ', max_label - width(&row.label) + 2));
    let size = row.size.as_deref().unwrap_or("");
    out.push_str(size);
    out.extend(std::iter::repeat_n(' ', 8_usize.saturating_sub(size.len())));
    out.push_str("  ");
    out.push_str(age);
  }
  out
}

fn format_age(seconds: u64) -> Option<String> {
  if seconds == 0 {
    return None;
  }
  let minutes = seconds / 60;
  let hours = minutes / 60;
  let days = hours / 24;
  let weeks = days / 7;
  let months = days / 30;
  Some(if months > 0 {
    format!("{months}mo ago")
  } else if weeks > 0 {
    format!("{weeks}w ago")
  } else if days > 0 {
    format!("{days}d ago")
  } else if hours > 0 {
    format!("{hours}h ago")
  } else if minutes > 0 {
    format!("{minutes}m ago")
  } else {
    "just now".to_owned()
  })
}

#[cfg(test)]
#[path = "listing_tests.rs"]
mod tests;
