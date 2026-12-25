use super::{
  Config, Direction, Effect, Event, Lab, Metric, Mode, Outcome, Refusal, RunRow, Snapshot, Status,
};

fn config() -> Config {
  Config {
    name: "speed".to_string(),
    goal: "faster parse".to_string(),
    metric: "ms".to_string(),
    unit: "ms".to_string(),
    direction: Direction::Lower,
    secondary: vec!["mem".to_string()],
    scope: vec!["src".to_string()],
    off_limits: Vec::new(),
    max_iterations: Some(4),
  }
}

fn metric(negative: bool, digits: u64, scale: u32) -> Metric {
  Metric {
    negative,
    digits,
    scale,
  }
}

/// What a step should answer.
enum Want {
  /// Taken with this effect, not stopped.
  Took(Effect),
  /// Taken with this effect, and the segment reached its cap.
  Stop(Effect),
  /// Refused with this text.
  No(&'static str),
}

impl Want {
  fn answer(&self) -> Result<Outcome, Refusal> {
    match self {
      Want::Took(effect) => Ok(Outcome {
        effect: *effect,
        stopped: false,
      }),
      Want::Stop(effect) => Ok(Outcome {
        effect: *effect,
        stopped: true,
      }),
      Want::No(text) => Err(Refusal {
        text: (*text).to_string(),
      }),
    }
  }
}

fn check(lab: &mut Lab, steps: Vec<(Event, Want)>) {
  for (event, want) in steps {
    assert_eq!(lab.step(&event).unwrap(), want.answer(), "{event:?}");
  }
}

fn line(text: &str) -> Event {
  Event::Line {
    text: text.to_string(),
  }
}

fn log(status: Status, justification: Option<&str>, deviations: u32) -> Event {
  Event::Log {
    status,
    description: format!("{status:?}"),
    justification: justification.map(str::to_string),
    deviations,
  }
}

fn finish(exit_code: i32) -> Event {
  Event::Finish {
    exit_code,
    timed_out: false,
  }
}

fn init(new_segment: bool, harness: bool) -> Event {
  Event::Init {
    config: config(),
    new_segment,
    harness,
  }
}

fn flag(run: u32) -> Event {
  Event::Flag {
    run,
    reason: "noise".to_string(),
  }
}

fn row(id: u32, status: Status, value: Metric, passed: bool) -> RunRow {
  RunRow {
    id,
    segment: 0,
    status: Some(status),
    abandoned: false,
    finished: true,
    metric: Some(value),
    metrics: Vec::new(),
    passed,
    flagged: false,
    description: format!("{status:?}"),
  }
}

/// Four runs of a capped segment: refusals, keeps that must beat every
/// kept run, the cap that stops the loop.
fn capped_session() -> Vec<(Event, Want)> {
  use Effect::{Commit, Nothing, Reset};
  vec![
            (
                Event::Start { run: 1 },
                Want::No("autoresearch: no experiment yet; call autoresearch.init() first"),
            ),
            (
                init(false, false),
                Want::No("autoresearch.init: build the benchmark harness first (a script that exits 0 and prints METRIC <name>=<value>), run it once, then call autoresearch.init() again"),
            ),
            (init(false, true), Want::Took(Nothing)),
            (
                Event::Start { run: 2 },
                Want::No("autoresearch.run: the next run is 1"),
            ),
            (Event::Start { run: 1 }, Want::Took(Nothing)),
            (line("compiling"), Want::Took(Nothing)),
            (line("METRIC ms=10"), Want::Took(Nothing)),
            (line("METRIC ms=12.50"), Want::Took(Nothing)),
            (line("METRIC\tmem=3 "), Want::Took(Nothing)),
            (finish(0), Want::Took(Nothing)),
            (log(Status::Keep, None, 0), Want::Took(Commit)),
            (Event::Start { run: 2 }, Want::Took(Nothing)),
            (line("METRIC ms=13"), Want::Took(Nothing)),
            (finish(0), Want::Took(Nothing)),
            (
                log(Status::Keep, None, 0),
                Want::No("autoresearch.log: 13 is not better than the best kept 12.5 (lower is better); log discard"),
            ),
            (
                log(Status::Crash, None, 0),
                Want::No("autoresearch.log: the run passed; log keep, discard or checks_failed"),
            ),
            (log(Status::Discard, None, 0), Want::Took(Reset)),
            (Event::Start { run: 3 }, Want::Took(Nothing)),
            (line("METRIC ms=11"), Want::Took(Nothing)),
            (finish(-1), Want::Took(Nothing)),
            (
                log(Status::Keep, None, 0),
                Want::No("autoresearch.log: the run failed (a non-zero exit or a timeout), so it cannot be kept; log crash or discard"),
            ),
            (log(Status::Crash, None, 0), Want::Took(Reset)),
            (Event::Start { run: 4 }, Want::Took(Nothing)),
            (line("METRIC ms=-0.5"), Want::Took(Nothing)),
            (finish(0), Want::Took(Nothing)),
            (
                log(Status::Keep, None, 2),
                Want::No("autoresearch.log: the run changed files outside the scope; a keep needs a justification"),
            ),
            (
                log(Status::Keep, Some("the parser moved"), 2),
                Want::Stop(Commit),
            ),
        ]
}

/// A session through the compiled core: the capped segment's snapshot,
/// a flag that drops a run from the best, a new segment that abandons
/// the pending run (the rule itself is pinned by
/// `laws/autoresearch/`).
#[test]
fn a_session_runs_in_the_core() {
  let mut lab = Lab::open().unwrap();
  check(&mut lab, capped_session());
  let mut first = row(1, Status::Keep, metric(false, 125, 1), true);
  first.metrics = vec![("mem".to_string(), metric(false, 3, 0))];
  let mut snapshot = Snapshot {
    config: Some(config()),
    segment: 0,
    mode: Mode::Off,
    runs: vec![
      first,
      row(2, Status::Discard, metric(false, 13, 0), true),
      row(3, Status::Crash, metric(false, 11, 0), false),
      row(4, Status::Keep, metric(true, 5, 1), true),
    ],
    pending: None,
    baseline: Some(metric(false, 125, 1)),
    best: Some(metric(true, 5, 1)),
    logged_in_segment: 4,
    // median 11.75, MAD 1, |-0.5 - 12.5| = 13
    confidence_tenths: Some(130),
  };
  assert_eq!(lab.snapshot().unwrap(), snapshot);

  check(
    &mut lab,
    vec![
      (
        flag(9),
        Want::No("autoresearch.flag: there is no logged run 9"),
      ),
      (flag(4), Want::Took(Effect::Nothing)),
    ],
  );
  snapshot.runs[3].flagged = true;
  snapshot.best = Some(metric(false, 125, 1));
  snapshot.confidence_tenths = None;
  assert_eq!(lab.snapshot().unwrap(), snapshot);

  check(
    &mut lab,
    vec![
      (Event::Start { run: 5 }, Want::Took(Effect::Nothing)),
      (init(true, true), Want::Took(Effect::Nothing)),
    ],
  );
  snapshot.runs.push(RunRow {
    id: 5,
    segment: 0,
    status: None,
    abandoned: true,
    finished: false,
    metric: None,
    metrics: Vec::new(),
    passed: false,
    flagged: false,
    description: String::new(),
  });
  snapshot.segment = 1;
  snapshot.mode = Mode::On;
  snapshot.baseline = None;
  snapshot.best = None;
  snapshot.logged_in_segment = 0;
  assert_eq!(lab.snapshot().unwrap(), snapshot);
}

/// The deviations are measured from the median of all metrics, the
/// smallest included: keeps of 2, 1 and 0 (median 1, MAD 1) put the
/// best 2 MADs from the baseline (a running minimum taken against the
/// baseline once answered none here; `confidence_exact`).
#[test]
fn confidence_counts_from_every_metric() {
  let mut lab = Lab::open().unwrap();
  let mut steps = vec![(init(false, true), Want::Took(Effect::Nothing))];
  for (run, value) in [(1, "2"), (2, "1"), (3, "0")] {
    steps.push((Event::Start { run }, Want::Took(Effect::Nothing)));
    steps.push((
      line(&format!("METRIC ms={value}")),
      Want::Took(Effect::Nothing),
    ));
    steps.push((finish(0), Want::Took(Effect::Nothing)));
    steps.push((log(Status::Keep, None, 0), Want::Took(Effect::Commit)));
  }
  check(&mut lab, steps);
  assert_eq!(lab.snapshot().unwrap().confidence_tenths, Some(20));
}

/// Metrics of 15 significant digits run in the compiled core: no Nat
/// past 2^48-1 is built from their digits (laws reason about unbounded
/// numbers, so only a run can show this). Keeps of 999999999999999,
/// 999999999999998 and 0.000000000000001 compare, print and feed the
/// confidence.
#[test]
fn fifteen_digit_metrics_run_in_the_core() {
  let mut lab = Lab::open().unwrap();
  let mut steps = vec![(init(false, true), Want::Took(Effect::Nothing))];
  for (run, value) in [
    (1, "999999999999999"),
    (2, "999999999999998"),
    (3, "0.000000000000001"),
  ] {
    steps.push((Event::Start { run }, Want::Took(Effect::Nothing)));
    steps.push((
      line(&format!("METRIC ms={value}")),
      Want::Took(Effect::Nothing),
    ));
    steps.push((finish(0), Want::Took(Effect::Nothing)));
    steps.push((log(Status::Keep, None, 0), Want::Took(Effect::Commit)));
  }
  steps.push((Event::Start { run: 4 }, Want::Took(Effect::Nothing)));
  steps.push((
    line("METRIC ms=999999999999999"),
    Want::Took(Effect::Nothing),
  ));
  steps.push((finish(0), Want::Took(Effect::Nothing)));
  check(&mut lab, steps);
  let snapshot = lab.snapshot().unwrap();
  assert_eq!(
    (snapshot.baseline, snapshot.best),
    (
      Some(metric(false, 999_999_999_999_999, 0)),
      Some(metric(false, 1, 15))
    )
  );
  assert_eq!(
            lab.step(&log(Status::Keep, None, 0)).unwrap(),
            Err(Refusal {
                text: "autoresearch.log: 999999999999999 is not better than the best kept 0.000000000000001 (lower is better); log discard".to_string()
            })
        );
}

/// The text of a metric is the core's: the one its refusals show.
#[test]
fn a_metric_prints_as_the_core_prints_it() {
  let shown: Vec<String> = [
    metric(false, 0, 0),
    metric(false, 3, 0),
    metric(true, 125, 1),
    metric(false, 5, 3),
    metric(false, 30, 0),
  ]
  .iter()
  .map(ToString::to_string)
  .collect();
  assert_eq!(shown, ["0", "3", "-12.5", "0.005", "30"]);
  let mut lab = Lab::open().unwrap();
  let mut cfg = config();
  cfg.direction = Direction::Higher;
  for event in [
    Event::Init {
      config: cfg,
      new_segment: false,
      harness: true,
    },
    Event::Start { run: 1 },
    line("METRIC ms=0.0050"),
    finish(0),
    log(Status::Keep, None, 0),
    Event::Start { run: 2 },
    line("METRIC ms=-000.00500"),
    finish(0),
  ] {
    assert!(lab.step(&event).unwrap().is_ok(), "{event:?}");
  }
  let best = metric(false, 5, 3);
  let worse = metric(true, 5, 3);
  assert_eq!(
            lab.step(&log(Status::Keep, None, 0)).unwrap(),
            Err(Refusal {
                text: format!(
                    "autoresearch.log: {worse} is not better than the best kept {best} (higher is better); log discard"
                )
            })
        );
}
