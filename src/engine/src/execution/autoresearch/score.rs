use std::collections::HashSet;

use anyhow::{ensure, Context as _};
use eukhe_bend::rules::autoresearch::{Config, Direction, Event, Lab, Metric};
use serde::{Deserialize, Deserializer};
use serde_json::value::RawValue;

#[derive(Deserialize)]
#[serde(remote = "Self", deny_unknown_fields)]
pub(super) struct Spec {
  pub(super) objective: String,
  #[serde(deserialize_with = "direction")]
  pub(super) direction: Direction,
  pub(super) repeats: usize,
  #[serde(deserialize_with = "threshold")]
  min_delta: f64,
  guards: Vec<Guard>,
  pub(super) frozen: Vec<String>,
  pub(super) assumptions: Vec<String>,
}

impl<'de> Deserialize<'de> for Spec {
  fn deserialize<D: Deserializer<'de>>(input: D) -> Result<Self, D::Error> {
    struct Object;

    impl<'a> serde::de::Visitor<'a> for Object {
      type Value = Spec;

      fn expecting(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.write_str("an experiment specification object")
      }

      fn visit_map<A: serde::de::MapAccess<'a>>(self, map: A) -> Result<Spec, A::Error> {
        Spec::deserialize(serde::de::value::MapAccessDeserializer::new(map))
      }
    }

    input.deserialize_map(Object)
  }
}

fn direction<'de, D: Deserializer<'de>>(input: D) -> Result<Direction, D::Error> {
  match String::deserialize(input)?.as_str() {
    "lower" => Ok(Direction::Lower),
    "higher" => Ok(Direction::Higher),
    _ => Err(serde::de::Error::custom("expected lower or higher")),
  }
}

#[derive(Deserialize)]
struct Guard(
  String,
  Comparison,
  #[serde(deserialize_with = "threshold")] f64,
);

fn threshold<'de, D: Deserializer<'de>>(input: D) -> Result<f64, D::Error> {
  let token = Box::<RawValue>::deserialize(input)?;
  let line = format!("METRIC threshold={}", token.get());
  readings("threshold", Direction::Lower, &[line])
    .and_then(|(metric, _)| number(metric))
    .map_err(serde::de::Error::custom)
}

#[derive(Deserialize)]
#[serde(try_from = "String")]
enum Comparison {
  Equal,
  AtMost,
  AtLeast,
}

impl TryFrom<String> for Comparison {
  type Error = &'static str;

  fn try_from(value: String) -> Result<Self, Self::Error> {
    match value.as_str() {
      "==" => Ok(Self::Equal),
      "<=" => Ok(Self::AtMost),
      ">=" => Ok(Self::AtLeast),
      _ => Err("expected ==, <= or >="),
    }
  }
}

fn relative(path: &str) -> bool {
  !path.contains(['\\', ':'])
    && !path.contains(char::is_control)
    && path.split('/').all(|part| {
      !matches!(part, "" | "." | "..")
        && part.trim() == part
        && !part.eq_ignore_ascii_case(".git")
        && !part.eq_ignore_ascii_case(".jj")
    })
}

fn step(lab: &mut Lab, event: &Event) -> anyhow::Result<()> {
  lab
    .step(event)?
    .map_err(|refusal| super::Refused(refusal.text))?;
  Ok(())
}

fn number(metric: Metric) -> anyhow::Result<f64> {
  let value = metric.to_string().parse::<f64>()?;
  ensure!(
    metric.digits() == 0 || value.is_normal(),
    "METRIC outside scoring precision"
  );
  Ok(value)
}

fn lab(name: &str, direction: Direction) -> anyhow::Result<Lab> {
  let mut lab = Lab::open()?;
  step(
    &mut lab,
    &Event::Init {
      config: Config {
        name: String::new(),
        goal: String::new(),
        metric: name.to_owned(),
        unit: String::new(),
        direction,
        secondary: Vec::new(),
        scope: Vec::new(),
        off_limits: Vec::new(),
        max_iterations: None,
      },
      new_segment: false,
      harness: true,
    },
  )?;
  Ok(lab)
}

impl Spec {
  fn check_repeats(&self) -> anyhow::Result<()> {
    ensure!(
      (3..=31).contains(&self.repeats) && !self.repeats.is_multiple_of(2),
      "repeats must be odd, 3 through 31"
    );
    Ok(())
  }

  pub(super) fn validate(&self) -> anyhow::Result<()> {
    self.check_repeats()?;
    ensure!(
      self.min_delta.is_finite() && self.min_delta >= 0.0,
      "min_delta must be finite and nonnegative"
    );
    ensure!(
      !self.assumptions.is_empty() && self.assumptions.iter().all(|text| !text.trim().is_empty()),
      "state the experiment assumptions"
    );
    ensure!(!self.frozen.is_empty(), "freeze the evaluator inputs");
    let mut paths = HashSet::new();
    for path in &self.frozen {
      ensure!(
        relative(path) && paths.insert(path),
        "invalid or duplicate frozen path: {path:?}"
      );
    }
    ensure!(!self.guards.is_empty(), "require at least one guard");
    lab(&self.objective, self.direction)?;
    let mut names = HashSet::from([&self.objective]);
    for Guard(name, _, limit) in &self.guards {
      ensure!(names.insert(name), "duplicate metric: {name}");
      lab(name, self.direction)?;
      ensure!(limit.is_finite(), "nonfinite guard for {name}");
    }
    Ok(())
  }

  pub(super) fn sample(&self, lines: &[String]) -> anyhow::Result<f64> {
    let (objective, metrics) = readings(&self.objective, self.direction, lines)?;
    for Guard(name, comparison, limit) in &self.guards {
      let (_, metric) = metrics
        .iter()
        .find(|(key, _)| key == name)
        .with_context(|| format!("missing guard METRIC {name}"))?;
      let observed = number(*metric)?;
      let (op, passed) = match comparison {
        Comparison::Equal => (
          "==",
          observed.partial_cmp(limit) == Some(std::cmp::Ordering::Equal),
        ),
        Comparison::AtMost => ("<=", observed <= *limit),
        Comparison::AtLeast => (">=", observed >= *limit),
      };
      ensure!(
        passed,
        "guard failed: expected {name} {op} {limit}, observed {observed}"
      );
    }
    number(objective)
  }

  fn summary(&self, samples: &[f64]) -> anyhow::Result<(f64, f64, f64)> {
    self.check_repeats()?;
    ensure!(
      samples.len() == self.repeats,
      "expected {} samples",
      self.repeats
    );
    ensure!(samples.iter().all(|x| x.is_finite()), "nonfinite sample");
    let mut sorted = samples.to_vec();
    sorted.sort_unstable_by(f64::total_cmp);
    Ok((
      sorted[0],
      sorted[self.repeats / 2],
      sorted[self.repeats - 1],
    ))
  }

  pub(super) fn median(&self, samples: &[f64]) -> anyhow::Result<f64> {
    let (_, median, _) = self.summary(samples)?;
    Ok(median)
  }

  pub(super) fn improvement(
    &self,
    baseline: &[f64],
    candidate: &[f64],
  ) -> anyhow::Result<Option<f64>> {
    let (low, before, high) = self.summary(baseline)?;
    let (candidate_low, after, candidate_high) = self.summary(candidate)?;
    let gain = match self.direction {
      Direction::Lower => before - after,
      Direction::Higher => after - before,
    };
    let noise = (high - low).max(candidate_high - candidate_low);
    ensure!(
      gain.is_finite() && noise.is_finite(),
      "metric difference overflow"
    );
    let scale = high
      .abs()
      .max(low.abs())
      .max(candidate_low.abs())
      .max(candidate_high.abs());
    let roundoff = scale * (4.0 * f64::EPSILON);
    Ok((gain - noise.max(self.min_delta) > roundoff).then_some(gain))
  }
}

fn readings(
  name: &str,
  direction: Direction,
  lines: &[String],
) -> anyhow::Result<(Metric, Vec<(String, Metric)>)> {
  let mut lab = lab(name, direction)?;
  step(&mut lab, &Event::Start { run: 1 })?;
  let mut emitted = 0;
  for line in lines {
    if line.trim_start().starts_with("METRIC") {
      step(&mut lab, &Event::Line { text: line.clone() })?;
      emitted += 1;
    }
  }
  let row = lab
    .snapshot()?
    .runs
    .into_iter()
    .next()
    .context("missing benchmark observations")?;
  let objective = row
    .metric
    .with_context(|| format!("missing or invalid METRIC {name}"))?;
  ensure!(
    emitted == 1 + row.metrics.len(),
    "duplicate or invalid METRIC output"
  );
  Ok((objective, row.metrics))
}

#[cfg(test)]
mod tests {
  use serde_json::{json, Value};

  use super::{Direction, Spec};

  fn settings() -> Value {
    json!({
      "objective": "time.ms-1", "direction": "lower", "repeats": 3, "min_delta": 0,
      "guards": [["checks", "==", 1], ["size", "<=", 10], ["rows", ">=", 100]],
      "frozen": ["test/inputs.txt"], "assumptions": ["fixed workload"]
    })
  }

  fn raw_spec(delta: &str, limit: &str) -> serde_json::Result<Spec> {
    serde_json::from_str(&format!(
      r#"{{
      "objective": "time", "direction": "lower", "repeats": 3, "min_delta": {delta},
      "guards": [["checks", ">=", {limit}]],
      "frozen": ["test"], "assumptions": ["fixed workload"]
    }}"#
    ))
  }

  #[test]
  fn rejects_unsupported_thresholds_before_rounding() {
    for token in [
      "1.00000000000000001",
      "1.000000000000001",
      "1e-400",
      "1e2",
      r#""1""#,
    ] {
      assert!(raw_spec("0", token).is_err(), "guard: {token}");
      assert!(raw_spec(token, "1").is_err(), "min_delta: {token}");
    }
  }

  #[test]
  fn honors_exact_decimal_thresholds() -> anyhow::Result<()> {
    let spec = raw_spec("0.2500", "1.00000000000001000")?;
    spec.validate()?;
    let mut lines = ["METRIC time=1", "METRIC checks=1"].map(str::to_owned);
    assert!(spec.sample(&lines).is_err());
    "METRIC checks=1.00000000000001".clone_into(&mut lines[1]);
    assert_eq!(spec.sample(&lines)?.to_bits(), 1.0_f64.to_bits());
    assert_eq!(spec.improvement(&[1.0; 3], &[0.75; 3])?, None);
    assert_eq!(spec.improvement(&[1.0; 3], &[0.5; 3])?, Some(0.5));
    Ok(())
  }

  #[test]
  fn rejects_ambiguous_or_empty_constraints() -> anyhow::Result<()> {
    let spec: Spec = serde_json::from_value(settings())?;
    spec.validate()?;
    let duplicate = format!(r#"{{"repeats":31,{}"#, &settings().to_string()[1..]);
    assert!(serde_json::from_str::<Spec>(&duplicate).is_err());
    let positional = json!(["ms", "lower", 3, 0, [["ok", "==", 1]], ["test"], ["seed"]]);
    assert!(serde_json::from_value::<Spec>(positional).is_err());
    for (field, value) in [
      ("guard", json!([])),
      ("guards", json!([])),
      ("guards", json!([["checks", "=", 1]])),
      ("guards", json!([["checks", "==", "1"]])),
      ("guards", json!([["time.ms-1", "<=", 10]])),
      ("guards", json!([["x", "==", 1], ["x", "==", 0]])),
      ("guards", json!([["a=b", "==", 1]])),
      ("objective", json!("")),
      ("objective", json!("time ms")),
      ("direction", json!(true)),
      ("repeats", json!(1)),
      ("repeats", json!(4)),
      ("repeats", json!(33)),
      ("min_delta", json!(-1)),
      ("assumptions", json!([])),
      ("assumptions", json!(["  "])),
      ("frozen", json!([])),
      ("frozen", json!(["a", "a"])),
    ] {
      let mut input = settings();
      input[field] = value;
      if let Ok(invalid) = serde_json::from_value::<Spec>(input) {
        assert!(invalid.validate().is_err(), "{field}");
      }
    }
    Ok(())
  }

  #[test]
  fn rejects_traversal_and_path_aliases() {
    for path in [
      "",
      ".",
      "..",
      "./a",
      "/a",
      "a//b",
      "a/../b",
      "a/",
      "a\\b",
      "C:/a",
      "a\0b",
      ".git/config",
    ] {
      assert!(!super::relative(path), "{path:?}");
    }
  }

  #[test]
  fn each_repeat_requires_unique_valid_readings_and_all_guards() -> anyhow::Result<()> {
    let spec: Spec = serde_json::from_value(settings())?;
    let lines = [
      "METRIC\ttime.ms-1=-0012.50 ",
      "METRIC checks=1",
      "METRIC size=10",
      "METRIC rows=100",
      "warming up",
      "METRIC extra=5",
    ]
    .map(str::to_owned);
    assert_eq!(spec.sample(&lines)?.to_bits(), (-12.5_f64).to_bits());
    for (index, bad) in [
      (0, "no objective"),
      (0, "METRIC time.ms-1=NaN"),
      (0, "METRIC time.ms-1=1e2"),
      (0, "METRIC time.ms-1=1234567890123456"),
      (1, "no guard"),
      (1, "METRIC checks=0"),
      (1, "METRIC checks=1.00000000000000001"),
      (2, "METRIC size=10.01"),
      (2, "METRIC size=-inf"),
      (3, "METRIC rows=99"),
      (4, "METRIC time.ms-1=0"),
      (4, "METRIC checks=1"),
      (4, "METRIC checks=invalid"),
      (4, " METRIC rows=0"),
    ] {
      let mut changed = lines.clone();
      bad.clone_into(&mut changed[index]);
      assert!(spec.sample(&changed).is_err(), "{bad}");
    }
    Ok(())
  }

  #[test]
  fn beats_both_full_spreads_and_delta_in_the_chosen_direction() -> anyhow::Result<()> {
    let mut spec: Spec = serde_json::from_value(settings())?;
    let base = [11.0, 9.0, 10.0];
    for value in [11.0, 10.0, 9.0, 8.0] {
      assert_eq!(spec.improvement(&base, &[value; 3])?, None);
    }
    assert_eq!(spec.improvement(&base, &[7.0, 100.0, 6.0])?, None);
    assert_eq!(spec.improvement(&base, &[7.0, 9.0, 6.0])?, None);
    assert_eq!(spec.improvement(&base, &[7.0, 8.0, 6.0])?, Some(3.0));
    spec.direction = Direction::Higher;
    spec.min_delta = 3.0;
    assert_eq!(spec.improvement(&base, &[7.0; 3])?, None);
    assert_eq!(spec.improvement(&base, &[13.0; 3])?, None);
    assert_eq!(spec.improvement(&base, &[12.0, 14.0, 16.0])?, None);
    assert_eq!(spec.improvement(&base, &[14.0; 3])?, Some(4.0));
    Ok(())
  }

  #[test]
  fn no_wins_from_roundoff_overflow_or_incomplete_runs() -> anyhow::Result<()> {
    let mut spec: Spec = serde_json::from_value(settings())?;
    assert_eq!(spec.improvement(&[0.8, 0.9, 1.0], &[0.7; 3])?, None);
    assert_eq!(spec.improvement(&[1.0; 3], &[0.4, 0.7, 0.7])?, None);
    spec.min_delta = 0.3;
    assert_eq!(spec.improvement(&[1.0; 3], &[0.7; 3])?, None);
    assert!(spec.improvement(&[f64::MAX; 3], &[f64::MIN; 3]).is_err());
    assert!(spec
      .improvement(&[f64::MAX, 1.0, f64::MIN], &[0.0; 3])
      .is_err());
    assert!(spec
      .improvement(&[1.0; 3], &[f64::MAX, 0.0, f64::MIN])
      .is_err());
    assert!(spec.median(&[0.0; 2]).is_err());
    assert!(spec.median(&[0.0, f64::NAN, 1.0]).is_err());
    assert!(spec.median(&[f64::INFINITY; 3]).is_err());
    Ok(())
  }
}
