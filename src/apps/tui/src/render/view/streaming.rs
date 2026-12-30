use super::AgentView;
use crate::render::markdown::MarkdownBlockCache;
use crate::transcript::chat::{
  render_assistant, AssistantMessage, ChatEntry, Detail, MessageBlock,
};
use crate::Line;

#[derive(Default)]
pub(super) struct StreamingRender {
  blocks: MarkdownBlockCache,
  last: Option<LastRender>,
}

struct LastRender {
  message: AssistantMessage,
  detail: Detail,
  theme_generation: u64,
  code_block_indent: String,
  width: usize,
  rows: Vec<Line>,
}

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
  pub(super) fn advance_paces(&mut self) {
    for index in self.ledger.committed()..self.chat.len() {
      let ChatEntry::Assistant(message) = &self.chat[index] else {
        continue;
      };
      let pace = match self.paces.entry(index) {
        std::collections::hash_map::Entry::Occupied(slot) => slot.into_mut(),
        std::collections::hash_map::Entry::Vacant(slot) if message.streaming => {
          slot.insert(crate::status::pace::Pace::default())
        }
        std::collections::hash_map::Entry::Vacant(_) => continue,
      };
      let arrived = paced_chars(message);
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

  pub fn resume_streaming_entry(&mut self, index: usize) -> bool {
    let Some(ChatEntry::Assistant(message)) = self.chat.get_mut(index) else {
      return false;
    };
    message.streaming = true;
    let shown = paced_chars(message);
    self
      .paces
      .insert(index, crate::status::pace::Pace::caught_up(shown));
    self.mark_entry_stale(index);
    true
  }

  pub fn end_streaming_entry(&mut self, index: usize) {
    if let Some(ChatEntry::Assistant(message)) = self.chat.get_mut(index) {
      if message.streaming {
        message.streaming = false;
        self.mark_entry_stale(index);
      }
    }
  }

  pub(super) fn pace_drained(&self, index: usize) -> bool {
    self.paces.get(&index).is_none_or(|pace| pace.drained())
  }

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
