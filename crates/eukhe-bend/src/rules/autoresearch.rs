use std::fmt;

use crate::wire::{Reader, WireError, Writer};
use crate::{Entry, Error, Stepper};

pub use eukhe_types::autoresearch::{Config, Direction, Event, Mode, Status};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Metric {
  negative: bool,
  digits: u64,
  scale: u32,
}

impl Metric {
  #[must_use]
  pub fn negative(&self) -> bool {
    self.negative
  }

  #[must_use]
  pub fn digits(&self) -> u64 {
    self.digits
  }

  #[must_use]
  pub fn scale(&self) -> u32 {
    self.scale
  }
}

impl fmt::Display for Metric {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    let digits = self.digits.to_string();
    if self.negative {
      f.write_str("-")?;
    }
    let scale = usize::try_from(self.scale).unwrap_or(usize::MAX);
    if scale == 0 {
      f.write_str(&digits)
    } else if digits.len() > scale {
      let (int, frac) = digits.split_at(digits.len() - scale);
      write!(f, "{int}.{frac}")
    } else {
      write!(f, "0.{}{digits}", "0".repeat(scale - digits.len()))
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Effect {
  Nothing,
  Commit,
  Reset,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Outcome {
  pub effect: Effect,
  pub stopped: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
  pub text: String,
}

#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunRow {
  pub id: u32,
  pub segment: u32,
  pub status: Option<Status>,
  pub abandoned: bool,
  pub finished: bool,
  pub metric: Option<Metric>,
  pub metrics: Vec<(String, Metric)>,
  pub passed: bool,
  pub flagged: bool,
  pub description: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Snapshot {
  pub config: Option<Config>,
  pub segment: u32,
  pub mode: Mode,
  pub runs: Vec<RunRow>,
  pub pending: Option<u32>,
  pub baseline: Option<Metric>,
  pub best: Option<Metric>,
  pub logged_in_segment: u32,
  pub confidence_tenths: Option<u32>,
}

#[derive(Debug)]
pub struct Lab {
  stepper: Stepper,
}

const SNAPSHOT: u32 = 7;

impl Lab {
  /// # Errors
  pub fn open() -> Result<Lab, Error> {
    let (stepper, ()) = Stepper::open_with(Entry::Autoresearch, |_| {}, get_open)?;
    Ok(Lab { stepper })
  }

  /// # Errors
  pub fn step(&mut self, event: &Event) -> Result<Result<Outcome, Refusal>, Error> {
    self.stepper.try_decide(|w| put_event(w, event), get_answer)
  }

  /// # Errors
  pub fn snapshot(&mut self) -> Result<Snapshot, Error> {
    self.stepper.try_decide(
      |w| {
        w.tag(SNAPSHOT);
      },
      get_snapshot,
    )
  }
}

fn put_strs(w: &mut Writer, xs: &[String]) {
  w.list(xs, |w, x| {
    w.str(x);
  });
}

fn put_config(w: &mut Writer, c: &Config) {
  w.str(&c.name).str(&c.goal).str(&c.metric).str(&c.unit);
  w.tag(c.direction as u32);
  put_strs(w, &c.secondary);
  put_strs(w, &c.scope);
  put_strs(w, &c.off_limits);
  w.optional(c.max_iterations, Writer::u32);
}

fn put_event(w: &mut Writer, e: &Event) {
  match e {
    Event::Init {
      config,
      new_segment,
      harness,
    } => {
      w.tag(0);
      put_config(w, config);
      w.bool(*new_segment).bool(*harness);
    }
    Event::Start { run } => {
      w.tag(1).u32(*run);
    }
    Event::Line { text } => {
      w.tag(2).str(text);
    }
    Event::Finish {
      exit_code,
      timed_out,
    } => {
      w.tag(3)
        .bool(*exit_code < 0)
        .u32(exit_code.unsigned_abs())
        .bool(*timed_out);
    }
    Event::Log {
      status,
      description,
      justification,
      deviations,
    } => {
      w.tag(4).tag(*status as u32).str(description);
      w.optional(justification.as_deref(), Writer::str);
      w.u32(*deviations);
    }
    Event::Flag { run, reason } => {
      w.tag(5).u32(*run).str(reason);
    }
    Event::SetMode(mode) => {
      w.tag(6).tag(*mode as u32);
    }
  }
}

fn get_open(r: &mut Reader<'_>) -> Result<(), WireError> {
  if !r.bool()? {
    return Err(WireError::malformed("an open lab"));
  }
  Ok(())
}

fn get_answer(r: &mut Reader<'_>) -> Result<Result<Outcome, Refusal>, WireError> {
  let answer = if r.tag_of(2, "an answer: taken or refused")? == 0 {
    let effect = r.choice(
      "an effect",
      &[Effect::Nothing, Effect::Commit, Effect::Reset],
    )?;
    let stopped = r.bool()?;
    Ok(Outcome { effect, stopped })
  } else {
    Err(Refusal {
      text: r.str()?.to_string(),
    })
  };
  Ok(answer)
}

fn get_strs(r: &mut Reader<'_>) -> Result<Vec<String>, WireError> {
  r.list(crate::wire::read_string)
}

fn get_config(r: &mut Reader<'_>) -> Result<Config, WireError> {
  let name = r.str()?.to_string();
  let goal = r.str()?.to_string();
  let metric = r.str()?.to_string();
  let unit = r.str()?.to_string();
  let direction = r.choice("a direction", &[Direction::Lower, Direction::Higher])?;
  let secondary = get_strs(r)?;
  let scope = get_strs(r)?;
  let off_limits = get_strs(r)?;
  let max_iterations = r.optional(Reader::u32)?;
  Ok(Config {
    name,
    goal,
    metric,
    unit,
    direction,
    secondary,
    scope,
    off_limits,
    max_iterations,
  })
}

fn get_status(r: &mut Reader<'_>) -> Result<Status, WireError> {
  r.choice("a status", Status::ALL)
}

fn get_metric(r: &mut Reader<'_>) -> Result<Metric, WireError> {
  let negative = r.bool()?;
  let count = r.count()?;
  if count > 15 {
    return Err(WireError::malformed("a metric of at most 15 digits"));
  }
  let mut digits: u64 = 0;
  for _ in 0..count {
    let d = r.nat()?;
    if d > 9 {
      return Err(WireError::malformed("a decimal digit"));
    }
    digits = digits * 10 + d;
  }
  let scale = r.u32()?;
  Ok(Metric {
    negative,
    digits,
    scale,
  })
}

fn get_row(r: &mut Reader<'_>) -> Result<RunRow, WireError> {
  let id = r.u32()?;
  let segment = r.u32()?;
  let status = r.optional(get_status)?;
  let abandoned = r.bool()?;
  let finished = r.bool()?;
  let metric = r.optional(get_metric)?;
  let metrics = r.list(|r| Ok((r.str()?.to_string(), get_metric(r)?)))?;
  let passed = r.bool()?;
  let flagged = r.bool()?;
  let description = r.str()?.to_string();
  Ok(RunRow {
    id,
    segment,
    status,
    abandoned,
    finished,
    metric,
    metrics,
    passed,
    flagged,
    description,
  })
}

fn get_snapshot(r: &mut Reader<'_>) -> Result<Snapshot, WireError> {
  let config = r.optional(get_config)?;
  let segment = r.u32()?;
  let mode = r.choice("a mode", &[Mode::On, Mode::Off])?;
  let runs = r.list(get_row)?;
  let pending = r.optional(Reader::u32)?;
  let baseline = r.optional(get_metric)?;
  let best = r.optional(get_metric)?;
  let logged_in_segment = r.u32()?;
  let confidence_tenths = r.optional(Reader::u32)?;
  Ok(Snapshot {
    config,
    segment,
    mode,
    runs,
    pending,
    baseline,
    best,
    logged_in_segment,
    confidence_tenths,
  })
}

#[cfg(test)]
mod tests {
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

  enum Want {
    Took(Effect),
    Stop(Effect),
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
}
