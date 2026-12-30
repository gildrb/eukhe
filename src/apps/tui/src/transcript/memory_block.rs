use eukhe_types::daemon::{
  MemoryStatusSnapshot, MemoryUpdate, MEMORY_VIEW_CEILING, MEMORY_VIEW_FLOOR,
};

use crate::render::style::Style;
use crate::{Line, Span};

#[must_use]
pub(crate) fn format_kb(bytes: u64) -> String {
  let tenths = bytes.saturating_mul(10).saturating_add(500) / 1000;
  format!("{}.{} KB", tenths / 10, tenths % 10)
}

/// `n thing` / `n things`.
pub(crate) fn plural(n: u64, one: &str, many: &str) -> String {
  format!("{n} {}", plural_word(n, one, many))
}

/// The singular/plural word for `n`.
pub(crate) fn plural_word<'a>(n: u64, one: &'a str, many: &'a str) -> &'a str {
  if n == 1 {
    one
  } else {
    many
  }
}

/// The English plural suffix (`n == 1` takes none).
pub(crate) fn plural_suffix(n: u64) -> &'static str {
  plural_word(n, "", "s")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MemoryState {
  AtRest,
  Reading(u64),
  Built { id: u64, count: u64 },
  Merged(u64),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MemoryGauge {
  pub view_bytes: u64,
  pub state: MemoryState,
}

impl MemoryGauge {
  #[must_use]
  pub fn seeded(view_bytes: u64) -> Self {
    Self {
      view_bytes,
      state: MemoryState::AtRest,
    }
  }

  #[must_use]
  pub fn after(&self, update: &MemoryUpdate) -> Self {
    match update {
      MemoryUpdate::Summarized { lines, view_bytes } => Self {
        view_bytes: *view_bytes,
        state: lines.last().map_or(self.state, |line| MemoryState::Built {
          id: line.id,
          count: line.count,
        }),
      },
      MemoryUpdate::Merged {
        pairs, after_bytes, ..
      } => Self {
        view_bytes: *after_bytes,
        state: MemoryState::Merged(*pairs),
      },
      MemoryUpdate::Retrieved {
        messages,
        view_bytes,
      } => Self {
        view_bytes: *view_bytes,
        state: MemoryState::Reading(*messages),
      },
      MemoryUpdate::Quiesced => Self::seeded(self.view_bytes),
    }
  }

  pub fn settle(&mut self) {
    self.state = MemoryState::AtRest;
  }

  #[must_use]
  pub fn text(&self) -> String {
    let size = crate::status::status_line::format_count(self.view_bytes);
    let cap = crate::status::status_line::format_count(MEMORY_VIEW_CEILING);
    match self.state {
      MemoryState::AtRest => format!("mem {size}/{cap}"),
      MemoryState::Reading(messages) => format!("mem {size}/{cap} read 0+{messages}"),
      MemoryState::Built { id, count } => format!("mem {size}/{cap} fold {id}+{count}"),
      MemoryState::Merged(pairs) => format!("mem {size}/{cap} merged {pairs}"),
    }
  }
}

#[must_use]
pub(crate) fn memory_status_header(status: &MemoryStatusSnapshot) -> String {
  format!(
    "memory: {}, view {} / {} (floor {}), {}, {} unsummarized, {} running, model {}",
    plural(status.messages, "message", "messages"),
    format_kb(status.view_bytes),
    format_kb(MEMORY_VIEW_CEILING),
    format_kb(MEMORY_VIEW_FLOOR),
    plural(status.lines, "line", "lines"),
    status.unsummarized,
    plural(status.running, "compaction", "compactions"),
    status.model.as_deref().unwrap_or("default"),
  )
}

pub(crate) fn wrapped(text: &str, indent: usize, style: Style, width: usize) -> Vec<Line> {
  let content = width.saturating_sub(indent + 2).max(1);
  crate::render::width::wrap_text(text, content)
    .into_iter()
    .enumerate()
    .map(|(index, row)| styled_row(row, if index == 0 { indent } else { indent + 2 }, style))
    .collect()
}

fn styled_row(row: Line, indent: usize, style: Style) -> Line {
  let mut out: Line = vec![Span::raw(" ".repeat(indent))];
  out.extend(
    row
      .into_iter()
      .map(|span| Span::styled(span.content, style)),
  );
  out
}

pub(crate) fn one_line(text: &str) -> String {
  crate::render::ansi::strip_ansi(&text.replace("\r\n", " "))
    .chars()
    .map(|c| match c {
      '\u{2028}' | '\u{2029}' => ' ',
      c if c.is_control() => ' ',
      c => c,
    })
    .collect()
}
