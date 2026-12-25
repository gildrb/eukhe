use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};

use eukhe_chord::delta::overlap;
use eukhe_chord::json::JsonValue;

use crate::harness::events::ToolOutputUpdate;
use crate::harness::live::SlotProgress;
use crate::harness::types::ToolDiagnostic;
use crate::types::{ConversationId, TaskId};

const OVERLAP_SCAN: usize = 65_536;

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ProgressChange {
  pub(crate) output: Option<ToolOutputUpdate>,
  pub(crate) details: Option<JsonValue>,
  pub(crate) diagnostics: Option<Vec<ToolDiagnostic>>,
}

impl ProgressChange {
  pub(crate) fn changed(&self) -> bool {
    self.output.is_some() || self.details.is_some() || self.diagnostics.is_some()
  }
}

pub(crate) type Deliver = Arc<dyn Fn(TaskId, &SlotProgress, &ProgressChange) + Send + Sync>;

pub(crate) type Source = Box<dyn Fn() -> SlotProgress + Send + Sync>;

struct Watcher {
  id: u64,
  conversation_id: ConversationId,
  deliver: Deliver,
}

struct Call {
  conversation_id: ConversationId,
  source: Source,
  published: SlotProgress,
}

#[derive(Default)]
struct Board {
  calls: HashMap<TaskId, Call>,
  watchers: Vec<Watcher>,
  next_watcher: u64,
}

#[derive(Clone, Default)]
pub struct LiveProgress {
  board: Arc<Mutex<Board>>,
}

pub(crate) type StopWatch = Box<dyn FnOnce() + Send>;

fn lock(board: &Mutex<Board>) -> MutexGuard<'_, Board> {
  board.lock().unwrap_or_else(PoisonError::into_inner)
}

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

  pub(crate) fn read(&self, task_id: TaskId) -> Option<SlotProgress> {
    lock(&self.board)
      .calls
      .get(&task_id)
      .map(|call| (call.source)())
  }

  pub(crate) fn remove(&self, task_id: TaskId) {
    lock(&self.board).calls.remove(&task_id);
  }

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
