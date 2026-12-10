//! A streaming assistant entry's render state. Text arrives a few times a
//! second while frames run at the spinner's pace, so most frames see the
//! message unchanged: those replay its last render whole, and a frame that
//! needs only the rows on screen copies only those.
//!
//! The text shows at a pace (`crate::pace`, rule 2):
//! each frame reveals part of what arrived, and a message that stopped
//! streaming stays live until all of it shows.

use super::AgentView;
use crate::chat::{render_assistant, AssistantMessage, ChatEntry, Detail, MessageBlock};
use crate::markdown::MarkdownBlockCache;
use crate::Line;

/// One streaming entry's caches: the per-block cache (settled blocks
/// replay while the final block grows) and the last full render.
#[derive(Default)]
pub(super) struct StreamingRender {
    blocks: MarkdownBlockCache,
    last: Option<LastRender>,
}

/// A full render and every input it was rendered from.
struct LastRender {
    message: AssistantMessage,
    detail: Detail,
    theme_generation: u64,
    code_block_indent: String,
    width: usize,
    rows: Vec<Line>,
}

/// The characters of `message` that pace: its text. A thinking block is
/// one summary row, so it shows whole the frame it arrives and never
/// holds the answer back.
fn paced_chars(message: &AssistantMessage) -> usize {
    message
        .blocks
        .iter()
        .map(|block| match block {
            MessageBlock::Thinking(_) => 0,
            MessageBlock::Text(text) => text.chars().count(),
        })
        .sum()
}

impl AgentView {
    /// One frame of every pace (model `pace.step`): each assistant entry
    /// not in scrollback that streams (or did and still has a backlog)
    /// takes the characters that arrived since the last frame, then
    /// reveals one paced step. The loader row a reveal held up after the
    /// turn ended goes down with the frame that shows the last of the
    /// text.
    pub(super) fn advance_paces(&mut self) {
        for index in self.ledger.committed()..self.chat.len() {
            let ChatEntry::Assistant(message) = &self.chat[index] else {
                continue;
            };
            let arrived = paced_chars(message);
            let pace = match self.paces.entry(index) {
                std::collections::hash_map::Entry::Occupied(slot) => slot.into_mut(),
                std::collections::hash_map::Entry::Vacant(slot) if message.streaming => {
                    slot.insert(crate::pace::Pace::default())
                }
                std::collections::hash_map::Entry::Vacant(_) => continue,
            };
            let more = if let Some(more) = arrived.checked_sub(pace.recv()) {
                more
            } else {
                pace.shrink_to(arrived);
                0
            };
            pace.frame(self.pace_rate, more);
        }
        if !self.is_pacing() {
            self.loader_held_by_pace = None;
        }
    }

    /// Continue the assistant entry at `index` as the open streaming
    /// message: a transcript rebuilt mid-message (an attach while the
    /// reply streams) holds the in-flight partial, and the frames that
    /// follow update it in place. It stays live for them, and the text it
    /// already holds shows whole: only what arrives later paces. `false`
    /// when no assistant entry sits at `index`.
    pub fn resume_streaming_entry(&mut self, index: usize) -> bool {
        let Some(ChatEntry::Assistant(message)) = self.chat.get_mut(index) else {
            return false;
        };
        message.streaming = true;
        let shown = paced_chars(message);
        self.paces
            .insert(index, crate::pace::Pace::caught_up(shown));
        self.mark_entry_stale(index);
        true
    }

    /// The open message at `index` ends without its final frame (the next
    /// message starts, or the turn or run ends): it stops streaming, so
    /// it settles once its pace shows all of it.
    pub fn end_streaming_entry(&mut self, index: usize) {
        if let Some(ChatEntry::Assistant(message)) = self.chat.get_mut(index) {
            if message.streaming {
                message.streaming = false;
                self.mark_entry_stale(index);
            }
        }
    }

    /// Whether the pace of the entry at `index` has all its text on
    /// screen (an entry never paced has).
    pub(super) fn pace_drained(&self, index: usize) -> bool {
        self.paces.get(&index).is_none_or(|pace| pace.drained())
    }

    /// The part of `message` (the entry at `index`) its pace shows:
    /// `None` when it shows all of it. The cut keeps the blocks in order,
    /// shows every thinking block whole, and holds the error row back
    /// until the text is all on screen.
    pub(super) fn paced_message(
        &self,
        index: usize,
        message: &AssistantMessage,
    ) -> Option<AssistantMessage> {
        let pace = self.paces.get(&index).filter(|pace| !pace.drained())?;
        let mut left = pace.shown();
        let mut blocks = Vec::with_capacity(message.blocks.len());
        for block in &message.blocks {
            let MessageBlock::Text(text) = block else {
                blocks.push(block.clone());
                continue;
            };
            if left == 0 {
                break;
            }
            let cut: String = text.chars().take(left).collect();
            left -= cut.chars().count();
            blocks.push(MessageBlock::Text(cut));
        }
        Some(AssistantMessage {
            blocks,
            has_tool_calls: message.has_tool_calls,
            streaming: true,
            error: None,
            aborted: false,
        })
    }

    /// Hand the rows of the streaming assistant `message` at `index` to
    /// `read`, re-rendering only when an input changed since the last
    /// frame.
    pub(super) fn with_streaming_rows<R>(
        &self,
        index: usize,
        message: &AssistantMessage,
        width: usize,
        read: impl FnOnce(&[Line]) -> R,
    ) -> R {
        let theme_generation = self.theme.generation();
        let mut caches = self.md_caches.borrow_mut();
        let state = caches.entry(index).or_default();
        let current = state.last.as_ref().is_some_and(|last| {
            last.width == width
                && last.detail == self.detail
                && last.theme_generation == theme_generation
                && last.code_block_indent == self.code_block_indent
                && last.message == *message
        });
        if !current {
            state.last = None;
        }
        let last = state.last.get_or_insert_with(|| LastRender {
            rows: render_assistant(
                message,
                self.detail,
                &self.theme,
                &self.code_block_indent,
                width,
                &mut state.blocks,
            ),
            message: message.clone(),
            detail: self.detail,
            theme_generation,
            code_block_indent: self.code_block_indent.clone(),
            width,
        });
        read(&last.rows)
    }
}
