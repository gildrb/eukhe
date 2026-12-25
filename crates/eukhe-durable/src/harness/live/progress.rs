use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};

use eukhe_chord::delta::overlap;
use eukhe_chord::json::JsonValue;

use crate::harness::events::ToolOutputUpdate;
use crate::harness::live::SlotProgress;
use crate::harness::types::ToolDiagnostic;
use crate::types::{ConversationId, TaskId};

/// How far back a new output window is searched for the text it shares
/// with the last one, in UTF-16 code units (as Chord's string diff).
const OVERLAP_SCAN: usize = 65_536;

/// One change of a running call's progress, as its observers get it: each
/// field is absent when it did not change.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ProgressChange {
  pub(crate) output: Option<ToolOutputUpdate>,
  /// The new details; `null` when they were removed.
  pub(crate) details: Option<JsonValue>,
  /// Every diagnostic so far.
  pub(crate) diagnostics: Option<Vec<ToolDiagnostic>>,
}

impl ProgressChange {
  pub(crate) fn changed(&self) -> bool {
    self.output.is_some() || self.details.is_some() || self.diagnostics.is_some()
  }
}

/// Receives each change of a call of its conversation: the call's task,
/// its whole progress after the change, and the change. Runs while the
/// board is locked, so it must not block or publish.
pub(crate) type Deliver = Arc<dyn Fn(TaskId, &SlotProgress, &ProgressChange) + Send + Sync>;

/// Reads everything a running call reported so far.
pub(crate) type Source = Box<dyn Fn() -> SlotProgress + Send + Sync>;

struct Watcher {
  id: u64,
  conversation_id: ConversationId,
  deliver: Deliver,
}

/// One running call on the board.
struct Call {
  conversation_id: ConversationId,
  source: Source,
  /// What the watchers got last.
  published: SlotProgress,
}

#[derive(Default)]
struct Board {
  calls: HashMap<TaskId, Call>,
  watchers: Vec<Watcher>,
  next_watcher: u64,
}

/// The Harness's board of running tool calls' progress: in memory only.
/// Clones share it.
#[derive(Clone, Default)]
pub struct LiveProgress {
  board: Arc<Mutex<Board>>,
}

/// Stops one watch of the board; idempotent.
pub(crate) type StopWatch = Box<dyn FnOnce() + Send>;

fn lock(board: &Mutex<Board>) -> MutexGuard<'_, Board> {
  board.lock().unwrap_or_else(PoisonError::into_inner)
}

/// UTF-8 byte offset of `units` UTF-16 code units into `text`.
fn utf16_to_byte(text: &str, units: usize) -> usize {
  let mut count = 0;
  for (index, c) in text.char_indices() {
    if count >= units {
      return index;
    }
    count += c.len_utf16();
  }
  text.len()
}

/// The output change from `before` to `after`, as Chord diffs a string: an
/// append, a trim of the front plus an append of what follows the shared
/// part, or the whole window when the bounded overlap search finds nothing.
fn output_change(before: Option<&str>, after: Option<&str>) -> Option<ToolOutputUpdate> {
  let set = |text: &str| ToolOutputUpdate::Set {
    set: text.to_owned(),
  };
  if before == after {
    return None;
  }
  let Some(after) = after else {
    return Some(set(""));
  };
  let Some(before) = before else {
    return Some(set(after));
  };
  if let Some(appended) = after.strip_prefix(before) {
    return Some(ToolOutputUpdate::Window {
      trim_start: None,
      append: Some(appended.to_owned()),
    });
  }
  let shared = overlap(before, after, OVERLAP_SCAN);
  if shared == 0 {
    return Some(set(after));
  }
  let appended = &after[utf16_to_byte(after, shared)..];
  Some(ToolOutputUpdate::Window {
    trim_start: Some(before.encode_utf16().count() - shared),
    append: (!appended.is_empty()).then(|| appended.to_owned()),
  })
}

/// The size of `change`: what a progress publication paces itself by.
fn change_bytes(change: &ProgressChange) -> usize {
  let output = if let Some(ToolOutputUpdate::Set { set }) = &change.output {
    set.len()
  } else if let Some(ToolOutputUpdate::Window { append, .. }) = &change.output {
    append.as_ref().map_or(0, String::len)
  } else {
    0
  };
  let details = change
    .details
    .as_ref()
    .map_or(0, |details| details.to_string().len());
  let diagnostics = change.diagnostics.as_ref().map_or(0, |diagnostics| {
    serde_json::to_string(diagnostics).map_or(0, |text| text.len())
  });
  output + details + diagnostics
}

impl LiveProgress {
  /// Put the running call `task_id` of `conversation_id` on the board;
  /// `source` reads what it reported. A call that is not on the board
  /// publishes nothing.
  pub(crate) fn start(&self, conversation_id: ConversationId, task_id: TaskId, source: Source) {
    lock(&self.board).calls.insert(
      task_id,
      Call {
        conversation_id,
        source,
        published: SlotProgress::default(),
      },
    );
  }

  /// Publish the progress of the running call `task_id`: read what it
  /// reported and hand what changed since its last publication to the
  /// watchers of its conversation. Returns the size of the change.
  pub(crate) fn publish(&self, task_id: TaskId) -> usize {
    let mut board = lock(&self.board);
    let Board {
      calls, watchers, ..
    } = &mut *board;
    let Some(call) = calls.get_mut(&task_id) else {
      return 0;
    };
    let progress = (call.source)();
    let previous = &call.published;
    let change = ProgressChange {
      output: output_change(previous.output.as_deref(), progress.output.as_deref()),
      details: (previous.details != progress.details)
        .then(|| progress.details.clone().unwrap_or(JsonValue::Null)),
      diagnostics: (previous.diagnostics != progress.diagnostics)
        .then(|| progress.diagnostics.clone().unwrap_or_default()),
    };
    let bytes = change_bytes(&change);
    if change.changed() {
      for watcher in watchers.iter() {
        if watcher.conversation_id == call.conversation_id {
          (watcher.deliver)(task_id, &progress, &change);
        }
      }
    }
    call.published = progress;
    bytes
  }

  /// Everything the call `task_id` reported, read now: it settles with
  /// this. The call stays on the board until [`Self::remove`], so a settle
  /// whose commit did not land, and the settle that follows it, still
  /// read it. `None` for a call that is not on the board, as every call
  /// after a crash.
  pub(crate) fn read(&self, task_id: TaskId) -> Option<SlotProgress> {
    lock(&self.board)
      .calls
      .get(&task_id)
      .map(|call| (call.source)())
  }

  /// Take the call `task_id` off the board once its settle committed.
  pub(crate) fn remove(&self, task_id: TaskId) {
    lock(&self.board).calls.remove(&task_id);
  }

  /// Watch the calls of `conversation_id`: what each of its running calls
  /// published last, and `deliver` for every later change, from the same
  /// instant. The returned function stops the watch.
  pub(crate) fn watch(
    &self,
    conversation_id: ConversationId,
    deliver: Deliver,
  ) -> (HashMap<TaskId, SlotProgress>, StopWatch) {
    let mut board = lock(&self.board);
    let current = board
      .calls
      .iter()
      .filter(|(_, call)| call.conversation_id == conversation_id)
      .map(|(task_id, call)| (*task_id, call.published.clone()))
      .collect();
    board.next_watcher += 1;
    let id = board.next_watcher;
    board.watchers.push(Watcher {
      id,
      conversation_id,
      deliver,
    });
    let weak: Weak<Mutex<Board>> = Arc::downgrade(&self.board);
    let stop: StopWatch = Box::new(move || {
      if let Some(board) = weak.upgrade() {
        lock(&board).watchers.retain(|watcher| watcher.id != id);
      }
    });
    (current, stop)
  }
}

#[cfg(test)]
#[path = "progress_tests.rs"]
mod tests;
