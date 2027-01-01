use std::collections::HashMap;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::notice::{Notice, NoticeKind, Omitted, Unit};

const MAX_DEPTH: usize = 2;
const CHILD_LIMIT: usize = 12;
const MAX_ENTRIES: usize = 16_384;
const MAX_PATH_BYTES: usize = 1 << 20;
const MAX_NAME_CHARS: usize = 512;
const SKIPPED_NAMES: [&str; 2] = [".git", "node_modules"];

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DirEntry {
  pub relative_path: String,
  pub is_dir: bool,
  pub size: Option<u64>,
  pub modified_ms: Option<u64>,
}

pub(super) fn list(directory: &Path) -> std::io::Result<Vec<DirEntry>> {
  let mut listing = Listing {
    entries: Vec::new(),
    remaining_entries: MAX_ENTRIES,
    remaining_bytes: MAX_PATH_BYTES,
  };
  listing.walk(directory, "", 1)?;
  Ok(listing.entries)
}

struct Listing {
  entries: Vec<DirEntry>,
  remaining_entries: usize,
  remaining_bytes: usize,
}

impl Listing {
  fn walk(&mut self, directory: &Path, prefix: &str, depth: usize) -> std::io::Result<()> {
    let mut children = Vec::new();
    for entry in std::fs::read_dir(directory)? {
      let entry = entry?;
      let file_name = entry.file_name();
      let name = file_name.to_string_lossy();
      if SKIPPED_NAMES.contains(&name.as_ref()) {
        continue;
      }
      let bytes = prefix.len() + usize::from(!prefix.is_empty()) + name.len();
      if self.remaining_entries == 0
        || bytes > self.remaining_bytes
        || name.chars().count() > MAX_NAME_CHARS
      {
        return Err(std::io::Error::other(format!(
        "Directory listing exceeds {MAX_ENTRIES} entries, {MAX_PATH_BYTES} path bytes or {MAX_NAME_CHARS} characters per name; use a narrower path or glob."
      )));
      }
      self.remaining_entries -= 1;
      self.remaining_bytes -= bytes;
      children.push((name.into_owned(), entry));
    }
    children.sort_by(|(a, _), (b, _)| a.cmp(b));
    if depth < MAX_DEPTH && children.windows(2).any(|pair| pair[0].0 == pair[1].0) {
      return Err(std::io::Error::other(
        "Directory names collide after UTF-8 conversion; use a narrower path.",
      ));
    }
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
      let mut entry_data = DirEntry {
        relative_path,
        is_dir,
        size: (!is_dir).then_some(metadata.len()),
        modified_ms,
      };
      if is_dir && depth < MAX_DEPTH {
        let index = self.entries.len();
        let parent = std::mem::take(&mut entry_data.relative_path);
        self.entries.push(entry_data);
        self.walk(&entry.path(), &parent, depth + 1)?;
        self.entries[index].relative_path = parent;
      } else {
        self.entries.push(entry_data);
      }
    }
    Ok(())
  }
}

pub(super) fn now_ms() -> u64 {
  SystemTime::now()
    .duration_since(UNIX_EPOCH)
    .ok()
    .and_then(|elapsed| u64::try_from(elapsed.as_millis()).ok())
    .unwrap_or(0)
}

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
  if rows.len() == 1 {
    "(empty directory)".clone_into(&mut rows[0].label);
  }
  let total_lines = rows.len()
    + rows
      .iter()
      .map(|row| row.label.matches('\n').count())
      .sum::<usize>();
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
  let text = format_rows(&rows, &(start..end));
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

fn format_rows(rows: &[Row], page: &std::ops::Range<usize>) -> String {
  let width = |label: &str| label.chars().count();
  let max_label = rows.iter().map(|row| width(&row.label)).max().unwrap_or(0);
  let mut out = String::new();
  let mut index = 0;
  for row in rows {
    if index >= page.end {
      break;
    }
    for part in row.label.split('\n') {
      if page.contains(&index) {
        if index > page.start {
          out.push('\n');
        }
        out.push_str(part);
      }
      index += 1;
    }
    if !page.contains(&(index - 1)) {
      continue;
    }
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
