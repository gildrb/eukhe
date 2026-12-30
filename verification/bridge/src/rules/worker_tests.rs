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

/// One call per event against the whole answer of the compiled core
/// (the rule itself is pinned by `laws/worker.bend`).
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

/// Main hands on the messages past its cursor, verbatim, then its note.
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
