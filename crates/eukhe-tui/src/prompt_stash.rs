use std::collections::HashMap;

use crate::editor::EditorPasteSnapshot;
use crate::image_load::LoadedImage;

/// One stashed editor draft: the marker text plus the collapsed-paste and
/// image registries its markers reference (TS `PromptStash`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PromptStash {
  /// The editor text, `[paste #N ...]` and `[image #N]` markers
  /// included.
  pub text: String,
  /// The collapsed pastes the text's markers reference (TS
  /// `pasteSnapshot`, captured by `snapshotPromptStashFrom`): without
  /// it a restored draft's paste markers would stay literal instead of
  /// expanding on submit.
  pub paste_snapshot: Option<EditorPasteSnapshot>,
  /// The referenced images, in marker order, keyed by marker id.
  pub images: Vec<(u64, LoadedImage)>,
  /// The auto-stash of a session switch: restored into the editor the
  /// next time the session's chat opens (TS `restoreOnOpen`).
  pub restore_on_open: bool,
}

/// One session's stash state (TS `PromptStashState`): the head draft plus
/// the drafts queued behind it. Only the head can be restored on open; a
/// restore pops it and promotes the queue's next draft to the head.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct PromptStashState {
  /// The restore candidate (TS `stash`).
  pub stash: Option<PromptStash>,
  /// The older drafts queued behind the head (TS `queuedStashes`).
  pub queued_stashes: Vec<PromptStash>,
}

impl PromptStashState {
  /// Whether the state holds no draft at all (the release condition).
  pub(crate) fn is_empty(&self) -> bool {
    self.stash.is_none() && self.queued_stashes.is_empty()
  }

  /// Stash `draft` as the session's head: an existing unrestored head
  /// (and its queue) lines up behind it, keeping its own restore
  /// semantics (TS `stashDraftForAgentsView`).
  pub fn stash_draft_head(&mut self, draft: PromptStash) {
    let mut ordered = Vec::with_capacity(self.queued_stashes.len() + 1);
    if let Some(existing) = self.stash.take() {
      ordered.push(existing);
    }
    ordered.append(&mut self.queued_stashes);
    self.stash = Some(draft);
    self.queued_stashes = ordered;
  }

  /// Take the head draft whatever its restore semantics, promoting the
  /// next queued draft to the head (TS `restorePromptStashIfEditorEmpty`
  /// with the default `stash` argument -- the manual `app.prompt.stash`
  /// arm and the post-submit restore: the key or an admitted submit
  /// returns whatever draft the session holds, manual or auto). The
  /// caller owns the editor-empty condition.
  pub fn take_head(&mut self) -> Option<PromptStash> {
    let head = self.stash.take();
    self.stash = if self.queued_stashes.is_empty() {
      None
    } else {
      Some(self.queued_stashes.remove(0))
    };
    head
  }

  /// Take the head draft when it is a restore-on-open auto-stash (TS
  /// `restorePromptStashOnOpen`'s `restoreOnOpen` gate: a manual stash
  /// never lands on an open or a switch -- only its own key restores
  /// it), promoting the next queued draft to the head. The caller owns
  /// the editor-empty condition.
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

/// The per-process store (TS `ClientPromptStashStore`): each chat binds the
/// state of the session it renders; a binding that ends up empty releases
/// with it. Entry identity is the map slot, so a release can only drop the
/// state the binding created -- never a draft another view stashed.
#[derive(Debug, Default)]
pub struct PromptStashStore {
  states: HashMap<String, PromptStashState>,
}

impl PromptStashStore {
  /// The state of `session_id`, created empty on first touch (TS
  /// `forSession`).
  pub(crate) fn for_session(&mut self, session_id: &str) -> &mut PromptStashState {
    self.states.entry(session_id.to_string()).or_default()
  }

  /// Release `session_id` when its state is empty (TS `release`): a
  /// session holding drafts keeps them for the next view that binds it.
  pub(crate) fn release(&mut self, session_id: &str) {
    if self
      .states
      .get(session_id)
      .is_some_and(PromptStashState::is_empty)
    {
      self.states.remove(session_id);
    }
  }

  /// How many sessions hold stash state (verifier surface).
  #[cfg(test)]
  pub(crate) fn len(&self) -> usize {
    self.states.len()
  }

  /// Whether no session holds stash state (verifier surface).
  #[cfg(test)]
  #[must_use]
  pub fn is_empty(&self) -> bool {
    self.states.is_empty()
  }
}

#[cfg(test)]
#[path = "prompt_stash_tests.rs"]
mod tests;
