use std::collections::HashMap;

use crate::editor::EditorPasteSnapshot;
use crate::image_load::LoadedImage;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PromptStash {
  pub text: String,
  pub paste_snapshot: Option<EditorPasteSnapshot>,
  pub images: Vec<(u64, LoadedImage)>,
  pub restore_on_open: bool,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct PromptStashState {
  pub stash: Option<PromptStash>,
  pub queued_stashes: Vec<PromptStash>,
}

impl PromptStashState {
  pub(crate) fn is_empty(&self) -> bool {
    self.stash.is_none() && self.queued_stashes.is_empty()
  }

  pub fn stash_draft_head(&mut self, draft: PromptStash) {
    let mut ordered = Vec::with_capacity(self.queued_stashes.len() + 1);
    if let Some(existing) = self.stash.take() {
      ordered.push(existing);
    }
    ordered.append(&mut self.queued_stashes);
    self.stash = Some(draft);
    self.queued_stashes = ordered;
  }

  pub fn take_head(&mut self) -> Option<PromptStash> {
    let head = self.stash.take();
    self.stash = if self.queued_stashes.is_empty() {
      None
    } else {
      Some(self.queued_stashes.remove(0))
    };
    head
  }

  pub fn take_head_restore_on_open(&mut self) -> Option<PromptStash> {
    if !self
      .stash
      .as_ref()
      .is_some_and(|stash| stash.restore_on_open)
    {
      return None;
    }
    self.take_head()
  }
}

#[derive(Debug, Default)]
pub struct PromptStashStore {
  states: HashMap<String, PromptStashState>,
}

impl PromptStashStore {
  pub(crate) fn for_session(&mut self, session_id: &str) -> &mut PromptStashState {
    self.states.entry(session_id.to_string()).or_default()
  }

  pub(crate) fn release(&mut self, session_id: &str) {
    if self
      .states
      .get(session_id)
      .is_some_and(PromptStashState::is_empty)
    {
      self.states.remove(session_id);
    }
  }

  #[cfg(test)]
  pub(crate) fn len(&self) -> usize {
    self.states.len()
  }

  #[cfg(test)]
  #[must_use]
  pub fn is_empty(&self) -> bool {
    self.states.is_empty()
  }
}

#[cfg(test)]
#[path = "prompt_stash_tests.rs"]
mod tests;
