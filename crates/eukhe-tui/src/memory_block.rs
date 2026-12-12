//! Live memory activity occupies the status gauge. `/memory` shows the
//! corresponding nodes and their summaries as raw text.

use eukhe_types::daemon::{
    MemoryStatusSnapshot, MemoryUpdate, MEMORY_VIEW_CEILING, MEMORY_VIEW_FLOOR,
};

use crate::style::Style;
use crate::{Line, Span};

/// A size in kilobytes (1000 bytes) to one decimal, rounded: `87.2 KB`.
/// The memory's sizes are decimal (its ceiling is 128,000 bytes), and the
/// startup chat-view row shares the convention.
#[must_use]
pub(crate) fn format_kb(bytes: u64) -> String {
    let tenths = bytes.saturating_mul(10).saturating_add(500) / 1000;
    format!("{}.{} KB", tenths / 10, tenths % 10)
}

/// `n thing` / `n things`.
fn count(n: u64, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// What the chat memory is doing to its view: the one state the `mem`
/// gauge shows. A live `memory_update` moves it; the compactor's quiet
/// signal and the end of a request bring it back to rest.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MemoryState {
    /// Nothing in flight: the view sits at its size.
    AtRest,
    /// A request read the view: the memory is entering a model call.
    Reading(u64),
    /// The newest built node, in `/memory` coordinates.
    Built { id: u64, count: u64 },
    /// Pairs folded into the current view.
    Merged(u64),
}

/// The status line's `mem` gauge: the view's size and what the memory is
/// doing to it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MemoryGauge {
    /// The view's size, in bytes of line text.
    pub view_bytes: u64,
    /// What the memory is doing.
    pub state: MemoryState,
}

impl MemoryGauge {
    /// The gauge a `get_memory` status seeds: the size, nothing in flight.
    #[must_use]
    pub fn seeded(view_bytes: u64) -> Self {
        Self {
            view_bytes,
            state: MemoryState::AtRest,
        }
    }

    /// The gauge after one live `update`: the view's new size when the
    /// update carries one (`Quiesced` keeps this gauge's), and the state
    /// it reports.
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

    /// A request ended: the memory's work of that request is over.
    pub fn settle(&mut self) {
        self.state = MemoryState::AtRest;
    }

    /// Sizes use the context segment's units; ranges match `/memory`.
    #[must_use]
    pub fn text(&self) -> String {
        let size = crate::status_line::format_count(self.view_bytes);
        let cap = crate::status_line::format_count(MEMORY_VIEW_CEILING);
        match self.state {
            MemoryState::AtRest => format!("mem {size}/{cap}"),
            MemoryState::Reading(messages) => format!("mem {size}/{cap} read 0+{messages}"),
            MemoryState::Built { id, count } => format!("mem {size}/{cap} fold {id}+{count}"),
            MemoryState::Merged(pairs) => format!("mem {size}/{cap} merged {pairs}"),
        }
    }
}

/// The `/memory` tree's header: `memory: T messages, view 87.2 KB / 128.0 KB
/// (floor 64.0 KB), 214 lines, 2 unsummarized, 1 compaction running, model
/// anthropic/claude-haiku-4-5`.
#[must_use]
pub(crate) fn memory_status_header(status: &MemoryStatusSnapshot) -> String {
    format!(
        "memory: {}, view {} / {} (floor {}), {}, {} unsummarized, {} running, model {}",
        count(status.messages, "message", "messages"),
        format_kb(status.view_bytes),
        format_kb(MEMORY_VIEW_CEILING),
        format_kb(MEMORY_VIEW_FLOOR),
        count(status.lines, "line", "lines"),
        status.unsummarized,
        count(status.running, "compaction", "compactions"),
        status.model.as_deref().unwrap_or("default"),
    )
}

/// `text` wrapped under a hanging indent: the first row after `indent`
/// columns, the continuation rows two columns deeper, every row within
/// `width`.
pub(crate) fn wrapped(text: &str, indent: usize, style: Style, width: usize) -> Vec<Line> {
    let content = width.saturating_sub(indent + 2).max(1);
    crate::width::wrap_text(text, content)
        .into_iter()
        .enumerate()
        .map(|(index, row)| styled_row(row, if index == 0 { indent } else { indent + 2 }, style))
        .collect()
}

fn styled_row(row: Line, indent: usize, style: Style) -> Line {
    let mut out: Line = vec![Span::raw(" ".repeat(indent))];
    out.extend(
        row.into_iter()
            .map(|span| Span::styled(span.content, style)),
    );
    out
}

/// `text` as one display line: line breaks (`\r\n`, `\n`, `\r`, the
/// Unicode separators), escape sequences and every other control character
/// (a tab, a backspace) as spaces, so a row never moves the terminal's
/// cursor and keeps its `id+n|` prefix. Display sanitization only: the view
/// the model sees is the core's.
pub(crate) fn one_line(text: &str) -> String {
    crate::ansi::strip_ansi(&text.replace("\r\n", " "))
        .chars()
        .map(|c| match c {
            '\u{2028}' | '\u{2029}' => ' ',
            c if c.is_control() => ' ',
            c => c,
        })
        .collect()
}

#[cfg(test)]
mod tests;
