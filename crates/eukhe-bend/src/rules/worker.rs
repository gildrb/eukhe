use crate::wire::{Reader, WireError, Writer};
use crate::{Entry, Error};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PauseMode {
  Run,
  Paused,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PauseState {
  pub mode: PauseMode,
  pub parked: Option<u64>,
  pub kept: Vec<u64>,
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GateKind {
  Request,
  Tool,
  Spawn,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PauseEvent {
  Pause,
  Resume,
  Gate { kind: GateKind, id: u64 },
  Done,
  Msg { id: u64, wakes: bool },
  End,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PauseVerdict {
  Go,
  Hold,
  Release(Vec<u64>),
  Kept,
  Pass,
  Ack,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ForwardPick {
  pub cursor: u64,
  pub picked: Vec<u64>,
  pub body: String,
}

const STEP: u32 = 0;
const FORWARD: u32 = 1;

/// # Errors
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
      _ => PauseVerdict::Ack,
    };
    Ok((next, verdict))
  })
}

/// # Errors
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
mod tests {
  use super::*;

  fn paused(parked: Option<u64>, kept: &[u64], inflight: u64) -> PauseState {
    PauseState {
      mode: PauseMode::Paused,
      parked,
      kept: kept.to_vec(),
      inflight,
    }
  }

  fn running(parked: Option<u64>, kept: &[u64], inflight: u64) -> PauseState {
    PauseState {
      mode: PauseMode::Run,
      parked,
      kept: kept.to_vec(),
      inflight,
    }
  }

  #[test]
  fn each_event_steps_in_the_core() {
    let steps = [
      pause_step(&PauseState::default(), PauseEvent::Pause),
      pause_step(&paused(Some(5), &[7], 1), PauseEvent::Resume),
      pause_step(
        &running(Some(5), &[], 1),
        PauseEvent::Gate {
          kind: GateKind::Tool,
          id: 6,
        },
      ),
      pause_step(
        &paused(None, &[], 1),
        PauseEvent::Gate {
          kind: GateKind::Spawn,
          id: 6,
        },
      ),
      pause_step(&paused(Some(6), &[], 1), PauseEvent::Done),
      pause_step(
        &paused(Some(6), &[7], 0),
        PauseEvent::Msg {
          id: 9,
          wakes: false,
        },
      ),
      pause_step(
        &paused(Some(6), &[7, 9], 0),
        PauseEvent::Msg {
          id: 10,
          wakes: true,
        },
      ),
      pause_step(
        &running(None, &[], 0),
        PauseEvent::Msg {
          id: 11,
          wakes: true,
        },
      ),
      pause_step(&paused(Some(6), &[7], 2), PauseEvent::End),
    ]
    .map(|step| step.expect("the core answers"));
    assert_eq!(
      steps,
      [
        (paused(None, &[], 0), PauseVerdict::Ack),
        (running(Some(5), &[], 1), PauseVerdict::Release(vec![7])),
        (running(None, &[], 2), PauseVerdict::Go),
        (paused(Some(6), &[], 1), PauseVerdict::Hold),
        (paused(Some(6), &[], 0), PauseVerdict::Ack),
        (paused(Some(6), &[7, 9], 0), PauseVerdict::Kept),
        (
          running(Some(6), &[], 0),
          PauseVerdict::Release(vec![7, 9, 10])
        ),
        (running(None, &[], 0), PauseVerdict::Pass),
        (paused(None, &[7], 0), PauseVerdict::Ack),
      ]
    );
  }

  #[test]
  fn the_core_picks_what_to_forward() {
    assert_eq!(
      forward_pick(1, &[(1, "a"), (5, " b "), (3, "c\n")], Some("n")).expect("the core answers"),
      ForwardPick {
        cursor: 5,
        picked: vec![5, 3],
        body: " b \n\nc\n\n\n[note from main] n".to_string(),
      }
    );
  }
}
