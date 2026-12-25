use super::{
  idle_after_stall, next_switch, retryable, wait, Cause, Facts, Idle, Policy, Switch, Tried, Wait,
  WaitInput, Wake,
};

/// The compiled core is reached: which timeouts arm, and a fire after
/// a life, during a hold and past the deadline (the rule itself is
/// pinned by `laws/retry_idle.bend`).
#[test]
fn the_idle_deadline_runs_in_the_core() {
  assert_eq!(
    [0.0, -1.0, f64::NAN].map(|ms| Idle::arm(ms, 1000).is_some()),
    [false, false, false]
  );
  let (mut idle, first) = Idle::arm(0.5, 1000).unwrap();
  idle.life(250);
  let after_life = idle.fire(1000);
  idle.hold();
  let held = idle.fire(5000);
  idle.free(5000);
  let fires = [after_life, held, idle.fire(6000), idle.fire(7000)];
  assert_eq!(
    (first, fires),
    (
      Wake::Sleep(1000),
      [
        Some(Wake::Sleep(250)),
        Some(Wake::Sleep(1000)),
        Some(Wake::Stall),
        None
      ]
    )
  );
}

#[test]
fn the_codec_carries_each_decision_through_the_core() {
  let facts = Facts {
    parked: false,
    limit: false,
    status: None,
    kind: Some(Cause::Unknown),
    transient_text: true,
  };
  assert!(retryable(facts).unwrap());
  let input = WaitInput {
    base_ms: 100,
    attempt: 4,
    cap_ms: 600,
    draw: 12_345,
    server_ms: None,
  };
  assert_eq!(wait(input).unwrap(), Wait::After(345));
  let tried = [
    Tried {
      at: 0,
      server_wait_ms: None,
    },
    Tried {
      at: 1,
      server_wait_ms: None,
    },
    Tried {
      at: 2,
      server_wait_ms: None,
    },
  ];
  let policy = Policy {
    max_switches: 8,
    base_delay_ms: 10,
    max_delay_ms: 200,
  };
  assert_eq!(
    next_switch(3, &tried, policy).unwrap(),
    Some(Switch {
      to: 0,
      delay_ms: 10
    })
  );
  assert_eq!(idle_after_stall(300_000).unwrap(), 600_000);
}

/// Regression: `base * 2^returns` past 2^48-1 stopped the process.
#[test]
fn saturated_inputs_never_stop_the_process() {
  let tried: Vec<Tried> = (0..60)
    .map(|i| Tried {
      at: i % 2,
      server_wait_ms: Some(u64::MAX),
    })
    .collect();
  let policy = Policy {
    max_switches: u32::MAX,
    base_delay_ms: u64::MAX,
    max_delay_ms: u64::MAX,
  };
  assert!(next_switch(2, &tried, policy).unwrap().is_some());
  let input = WaitInput {
    base_ms: u64::MAX,
    attempt: u32::MAX,
    cap_ms: 0,
    draw: 7,
    server_ms: Some(u64::MAX),
  };
  assert!(matches!(wait(input).unwrap(), Wait::After(_)));
  assert_eq!(
    idle_after_stall(u64::MAX).unwrap(),
    crate::wire::NAT_MAX / 2 * 2
  );
}
