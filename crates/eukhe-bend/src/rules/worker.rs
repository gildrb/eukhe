use crate::wire::{Reader, WireError, Writer};
use crate::{Entry, Error};

/// Whether the worker tree runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PauseMode {
  Run,
  Paused,
}

/// The pause state of a worker tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PauseState {
  pub mode: PauseMode,
  /// The boundary held while paused (the id its gate named).
  pub parked: Option<u64>,
  /// The messages kept while paused, in arrival order.
  pub kept: Vec<u64>,
  /// The tool calls that started and did not end.
  pub inflight: u64,
}

impl Default for PauseState {
  /// A new tree: running, nothing parked, kept or in flight.
  fn default() -> Self {
    Self {
      mode: PauseMode::Run,
      parked: None,
      kept: Vec::new(),
      inflight: 0,
    }
  }
}

/// What a run is about to start.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GateKind {
  Request,
  Tool,
  Spawn,
}

/// What happened to the worker tree.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PauseEvent {
  Pause,
  Resume,
  /// The run is about to start a boundary; `id` names it.
  Gate {
    kind: GateKind,
    id: u64,
  },
  /// A tool call that started ended.
  Done,
  /// A message reached the session; `wakes`: a user message or a forward
  /// from main (it wakes a paused tree), else a report or a note.
  Msg {
    id: u64,
    wakes: bool,
  },
  /// The run ended.
  End,
}

/// The answer to an event.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PauseVerdict {
  /// Start the boundary.
  Go,
  /// Wait at the boundary.
  Hold,
  /// These kept messages go to the run now, in order.
  Release(Vec<u64>),
  /// The message waits.
  Kept,
  /// The message goes as it would without the pause.
  Pass,
  /// Noted.
  Ack,
}

/// What main hands on: the new cursor, the seqs handed on, and the text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ForwardPick {
  pub cursor: u64,
  pub picked: Vec<u64>,
  pub body: String,
}

/// The request tags of the entry.
const STEP: u32 = 0;
const FORWARD: u32 = 1;

/// The state after `event`, and the answer to it.
///
/// # Errors
///
/// A number past the wire's bound (99 999 999 999 999), or a failed call to
/// the compiled core.
pub fn pause_step(
  state: &PauseState,
  event: PauseEvent,
) -> Result<(PauseState, PauseVerdict), Error> {
  let mut w = Writer::new();
  w.tag(STEP);
  put_state(&mut w, state);
  match event {
    PauseEvent::Pause => w.tag(0),
    PauseEvent::Resume => w.tag(1),
    PauseEvent::Gate { kind, id } => w.tag(2).nat(kind_code(kind)).nat(id),
    PauseEvent::Done => w.tag(3),
    PauseEvent::Msg { id, wakes } => w.tag(4).nat(id).bool(wakes),
    PauseEvent::End => w.tag(5),
  };
  Entry::Worker.query(&mut w, |r| {
    let next = read_state(r)?;
    let verdict = match r.tag_of(6, "a pause verdict")? {
      0 => PauseVerdict::Go,
      1 => PauseVerdict::Hold,
      2 => PauseVerdict::Release(r.list(Reader::nat)?),
      3 => PauseVerdict::Kept,
      4 => PauseVerdict::Pass,
      // `tag_of` answers a tag below 6: this is 5.
      _ => PauseVerdict::Ack,
    };
    Ok((next, verdict))
  })
}

/// Main's user `messages` (seq, text, in transcript order) past `cursor`,
/// handed on with main's `note`.
///
/// # Errors
///
/// A number or text past the wire's bounds, or a failed call to the
/// compiled core.
pub fn forward_pick(
  cursor: u64,
  messages: &[(u64, &str)],
  note: Option<&str>,
) -> Result<ForwardPick, Error> {
  let mut w = Writer::new();
  w.tag(FORWARD).nat(cursor).count(messages.len());
  for (seq, text) in messages {
    w.nat(*seq).str(text);
  }
  w.optional(note, Writer::str);
  Entry::Worker.query(&mut w, |r| {
    Ok(ForwardPick {
      cursor: r.nat()?,
      picked: r.list(Reader::nat)?,
      body: r.str()?.to_string(),
    })
  })
}

fn kind_code(kind: GateKind) -> u64 {
  kind as u64
}

fn put_state(w: &mut Writer, state: &PauseState) {
  w.tag(state.mode as u32);
  w.optional(state.parked, Writer::nat);
  w.count(state.kept.len());
  for id in &state.kept {
    w.nat(*id);
  }
  w.nat(state.inflight);
}

fn read_state(r: &mut Reader<'_>) -> Result<PauseState, WireError> {
  let mode = r.choice("a pause mode", &[PauseMode::Run, PauseMode::Paused])?;
  let parked = r.optional(Reader::nat)?;
  let kept = r.list(Reader::nat)?;
  let inflight = r.nat()?;
  Ok(PauseState {
    mode,
    parked,
    kept,
    inflight,
  })
}

#[cfg(test)]
#[path = "worker_tests.rs"]
mod tests;
