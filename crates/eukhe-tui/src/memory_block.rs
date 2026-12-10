//! The chat memory in the chrome (`OptChat`) and the transcript: the
//! status line's `mem` gauge the live `memory_update`s move, one compact
//! transcript row per update so the memory is never a black box, plus the
//! status header and the sanitizing helpers the `/memory` tree
//! ([`crate::memory_tree`]) shares. Line text is raw, never markdown.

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

/// One compact transcript row for a live `memory_update`: what the memory
/// did, its sizes in the gauge's decimal form. `Quiesced` is silence -- a
/// quiet stretch is not news.
#[must_use]
pub fn memory_row(update: &MemoryUpdate) -> Option<String> {
    match update {
        MemoryUpdate::Summarized { lines, .. } => match lines.len() {
            1 => Some("mem +1 node".to_string()),
            count => Some(format!("mem +{count} nodes")),
        },
        MemoryUpdate::Merged {
            pairs,
            before_bytes,
            after_bytes,
        } => Some(format!(
            "mem merged {pairs} {} {}",
            if *pairs == 1 { "pair" } else { "pairs" },
            format_count(*before_bytes, *after_bytes),
        )),
        MemoryUpdate::Retrieved { messages, .. } => match messages {
            1 => Some("mem read 1 message".to_string()),
            count => Some(format!("mem read {count} messages")),
        },
        MemoryUpdate::Quiesced => None,
    }
}

/// `87.2K -> 64.0K`, the gauge's size form on both sides of a merge.
fn format_count(before: u64, after: u64) -> String {
    format!(
        "{} -> {}",
        crate::status_line::format_count(before),
        crate::status_line::format_count(after)
    )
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
    Reading,
    /// The compactor is building nodes or merging the view down.
    Compacting,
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
            MemoryUpdate::Summarized { view_bytes, .. } => Self {
                view_bytes: *view_bytes,
                state: MemoryState::Compacting,
            },
            MemoryUpdate::Merged { after_bytes, .. } => Self {
                view_bytes: *after_bytes,
                state: MemoryState::Compacting,
            },
            MemoryUpdate::Retrieved { view_bytes, .. } => Self {
                view_bytes: *view_bytes,
                state: MemoryState::Reading,
            },
            MemoryUpdate::Quiesced => Self {
                view_bytes: self.view_bytes,
                state: MemoryState::AtRest,
            },
        }
    }

    /// A request ended: the memory's work of that request is over.
    pub fn settle(&mut self) {
        self.state = MemoryState::AtRest;
    }

    /// `mem 1.1K/128K`: the view's size against the ceiling, formatted
    /// like the context segment's sizes (`format_count`), then what the
    /// memory is doing to it -- ` read` while a request takes the view,
    /// ` compacting` while the compactor works on it. Never a count,
    /// never a node id.
    #[must_use]
    pub fn text(&self) -> String {
        let mut text = format!(
            "mem {}/{}",
            crate::status_line::format_count(self.view_bytes),
            crate::status_line::format_count(MEMORY_VIEW_CEILING)
        );
        match self.state {
            MemoryState::AtRest => {}
            MemoryState::Reading => text.push_str(" read"),
            MemoryState::Compacting => text.push_str(" compacting"),
        }
        text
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
