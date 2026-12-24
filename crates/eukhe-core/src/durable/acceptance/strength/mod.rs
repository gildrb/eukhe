mod attack;
mod changes;
mod mutants;
mod scratch;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use eukhe_bend::rules::verify::{Evidence, Verdict};
use eukhe_budget::PROGRAM_LABEL;
use eukhe_chord::context::{await_with_context, Context};
use eukhe_durable::session::{SessionError, SessionResult};
use eukhe_types::acceptance::Survivor;
use futures::future::BoxFuture;

pub(crate) use attack::{AttackProbe, Attacker, Gauged, ModelAttacker, MAX_ATTACKS};
pub(crate) use changes::baseline;
use mutants::Mutant;
use scratch::Scratch;

use super::evidence::{ran_of, Ran};
use crate::autonomous::run_gate_command;
use crate::durable::budget::{BudgetGate, ToolOutcome};

pub(crate) const MAX_BREAKS: usize = 24;
const MAX_SURVIVORS: usize = 8;
const MAX_COPIES: usize = 4;
const MIN_BREAK_TIMEOUT_MS: u64 = 10_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Pass {
  Exit(u32),
  Holds,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Probe {
  pub(crate) command: String,
  pub(crate) pass: Pass,
  pub(crate) timeout_ms: u64,
  pub(crate) protected: Vec<String>,
  pub(crate) workspace: PathBuf,
  pub(crate) baseline: Option<String>,
  pub(crate) at: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Measurement {
  pub(crate) caught: u64,
  pub(crate) ran: u64,
  pub(crate) planned: u64,
  pub(crate) survivors: Vec<Survivor>,
  pub(crate) note: Option<String>,
}

impl Measurement {
  fn none(planned: usize, note: String) -> Self {
    Self {
      caught: 0,
      ran: 0,
      planned: count(planned),
      survivors: Vec::new(),
      note: Some(note),
    }
  }
}

fn count(n: usize) -> u64 {
  u64::try_from(n).unwrap_or(u64::MAX)
}

pub(crate) trait Breaker: Send + Sync {
  fn measure<'a>(
    &'a self,
    probe: Probe,
    cx: &'a Context,
  ) -> BoxFuture<'a, SessionResult<Measurement>>;
}

pub(crate) struct MutantBreaker {
  pub(crate) budget: Arc<BudgetGate>,
}

impl Breaker for MutantBreaker {
  fn measure<'a>(
    &'a self,
    probe: Probe,
    cx: &'a Context,
  ) -> BoxFuture<'a, SessionResult<Measurement>> {
    Box::pin(measure(&self.budget, probe, cx))
  }
}

fn check_file(path: &str, protected: &[String]) -> bool {
  const TEST_DIRS: &[&str] = &["test", "tests", "__tests__", "spec", "proof", "proofs"];
  let name = path.rsplit('/').next().unwrap_or(path);
  protected.iter().any(|file| file == path)
    || path
      .split('/')
      .rev()
      .skip(1)
      .any(|dir| TEST_DIRS.contains(&dir))
    || name.starts_with("test_")
    || name.contains("_test.")
    || name.contains(".test.")
    || name.contains(".spec.")
    || name == "PROOF.bend"
    || name == "LAWS.bend"
}

fn changed_code<'a>(
  workspace: &'a Path,
  baseline: Option<&str>,
  protected: &'a [String],
) -> Result<impl Iterator<Item = (changes::Changed, String)> + 'a, String> {
  let changed = changes::changed_lines(workspace, baseline).map_err(|unknown| unknown.text())?;
  Ok(
    changed
      .into_iter()
      .filter(move |file| !check_file(&file.path, protected))
      .filter_map(move |file| {
        let text = std::fs::read_to_string(workspace.join(&file.path)).ok()?;
        Some((file, text))
      }),
  )
}

fn plan(
  workspace: &Path,
  baseline: Option<&str>,
  protected: &[String],
) -> Result<Vec<Mutant>, String> {
  let mut planned = Vec::new();
  for (file, text) in changed_code(workspace, baseline, protected)? {
    let lines: Vec<&str> = text.lines().collect();
    let tests_from = (mutants::Lang::of(&file.path) == mutants::Lang::Rust)
      .then(|| lines.iter().position(|line| line.trim() == "#[cfg(test)]"))
      .flatten()
      .unwrap_or(lines.len());
    for number in file.lines {
      let index = usize::try_from(number)
        .unwrap_or(usize::MAX)
        .saturating_sub(1);
      if let Some(line) = lines.get(index).filter(|_| index < tests_from) {
        planned.extend(mutants::of_line(&file.path, number, line));
      }
    }
  }
  Ok(planned)
}

enum Outcome {
  Caught,
  Survived,
  NotRun(String),
}

/// # Errors
async fn run_check(
  budget: &Arc<BudgetGate>,
  command: &str,
  dir: &Path,
  timeout_ms: u64,
  cx: &Context,
) -> SessionResult<Result<Ran, String>> {
  let outcome = budget
    .gated_call(
      format!("{PROGRAM_LABEL}acceptance-break"),
      cx.clone(),
      |cx| async move {
        await_with_context(run_gate_command(command, dir, timeout_ms), &cx)
          .await
          .map(|result| ran_of(result, timeout_ms))
      },
    )
    .await;
  match outcome {
    ToolOutcome::Ran(Ok(ran)) => Ok(Ok(ran)),
    ToolOutcome::Ran(Err(aborted)) => Err(SessionError::Aborted(aborted)),
    ToolOutcome::Refused(_) => Ok(Err(
      "the run's budget left no room for more breaks".to_owned(),
    )),
  }
}

fn outcome(pass: Pass, ran: &Ran) -> SessionResult<Outcome> {
  Ok(match (ran.verdict(pass, None)?, ran.evidence) {
    (Verdict::Confirmed, _) => Outcome::Survived,
    (Verdict::Broken, Evidence::SpawnFailed) => {
      Outcome::NotRun(format!("a break's run {}", ran.summary))
    }
    (Verdict::Broken | Verdict::Refuted, _) => Outcome::Caught,
    (Verdict::Unjudged, _) => Outcome::NotRun("a break's run was cancelled".to_owned()),
  })
}

#[derive(Default)]
struct Share {
  caught: u64,
  ran: u64,
  survivors: Vec<Survivor>,
  note: Option<String>,
}

/// # Errors
async fn run_share(
  budget: &Arc<BudgetGate>,
  probe: &Probe,
  copy: &Scratch,
  breaks: Vec<Mutant>,
  timeout_ms: u64,
  cx: &Context,
) -> SessionResult<Share> {
  let mut share = Share::default();
  for mutant in breaks {
    let path = copy.root().join(&mutant.path);
    let Ok(original) = std::fs::read_to_string(&path) else {
      share.note = Some(format!(
        "{} could not be read in the scratch copy",
        mutant.path
      ));
      break;
    };
    let broken = broken_text(&original, &mutant);
    if let Err(error) = std::fs::write(&path, broken) {
      share.note = Some(format!("{} could not be broken: {error}", mutant.path));
      break;
    }
    drop_bytecode(&path);
    let ran = run_check(budget, &probe.command, copy.root(), timeout_ms, cx).await;
    let restored = std::fs::write(&path, &original);
    drop_bytecode(&path);
    let ran = ran?;
    if let Err(error) = restored {
      share.note = Some(format!("{} could not be put back: {error}", mutant.path));
      break;
    }
    let ended = match ran {
      Ok(ran) => outcome(probe.pass, &ran)?,
      Err(reason) => Outcome::NotRun(reason),
    };
    match ended {
      Outcome::Caught => {
        share.caught += 1;
        share.ran += 1;
      }
      Outcome::Survived => {
        share.ran += 1;
        share.survivors.push(Survivor {
          path: mutant.path,
          line: mutant.line,
          change: mutant.change,
        });
      }
      Outcome::NotRun(reason) => {
        share.note = Some(reason);
        break;
      }
    }
  }
  Ok(share)
}

fn drop_bytecode(path: &Path) {
  if let Some(dir) = path.parent() {
    let _ = std::fs::remove_dir_all(dir.join("__pycache__"));
  }
}

fn broken_text(original: &str, mutant: &Mutant) -> String {
  let index = usize::try_from(mutant.line)
    .unwrap_or(usize::MAX)
    .saturating_sub(1);
  let mut lines = original.split_inclusive('\n');
  let offset = lines.by_ref().take(index).map(str::len).sum();
  let Some(line) = lines.next() else {
    return original.to_owned();
  };
  let len = line.trim_end_matches(['\n', '\r']).len();
  mutants::splice(original, offset, len, &mutant.text)
}

fn break_timeout(unbroken_ms: u64, limit_ms: u64) -> u64 {
  unbroken_ms
    .saturating_mul(3)
    .saturating_add(5000)
    .max(MIN_BREAK_TIMEOUT_MS)
    .min(limit_ms)
}

fn copies(planned: usize) -> usize {
  let cores = std::thread::available_parallelism().map_or(1, std::num::NonZero::get);
  (cores / 2).clamp(1, MAX_COPIES).min(planned)
}

async fn copy_of(workspace: &Path) -> Result<Scratch, String> {
  let workspace = workspace.to_path_buf();
  tokio::task::spawn_blocking(move || scratch::copy(&workspace))
    .await
    .map_err(|error| error.to_string())
    .and_then(|copied| copied.map_err(|error| error.to_string()))
    .map_err(|error| format!("a scratch copy of the workspace could not be made: {error}"))
}

/// # Errors
async fn measure(
  budget: &Arc<BudgetGate>,
  probe: Probe,
  cx: &Context,
) -> SessionResult<Measurement> {
  let (workspace, baseline, protected) = (
    probe.workspace.clone(),
    probe.baseline.clone(),
    probe.protected.clone(),
  );
  let planned =
    tokio::task::spawn_blocking(move || plan(&workspace, baseline.as_deref(), &protected))
      .await
      .map_err(SessionError::other)?;
  let breaks = match planned {
    Err(note) => return Ok(Measurement::none(0, note)),
    Ok(all) => mutants::sample(all, MAX_BREAKS, probe.at),
  };
  let planned = breaks.len();
  if planned == 0 {
    return Ok(Measurement::none(
      0,
      "the task changed no line of code that eukhe can break".to_owned(),
    ));
  }
  let first = match copy_of(&probe.workspace).await {
    Ok(copy) => copy,
    Err(note) => return Ok(Measurement::none(planned, note)),
  };
  let started = Instant::now();
  let unbroken = match run_check(budget, &probe.command, first.root(), probe.timeout_ms, cx).await?
  {
    Ok(ran) => ran,
    Err(note) => return Ok(Measurement::none(planned, note)),
  };
  if unbroken.verdict(probe.pass, None)? != Verdict::Confirmed {
    return Ok(Measurement::none(
            planned,
            format!(
                "the check does not pass unbroken in a scratch copy of the workspace ({}), so its breaks show nothing",
                unbroken.summary
            ),
        ));
  }
  let unbroken_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
  let timeout_ms = break_timeout(unbroken_ms, probe.timeout_ms);
  let mut copies_made = vec![first];
  for _ in 1..copies(planned) {
    let Ok(copy) = copy_of(&probe.workspace).await else {
      break;
    };
    copies_made.push(copy);
  }
  let mut shares: Vec<Vec<Mutant>> = vec![Vec::new(); copies_made.len()];
  for (index, mutant) in breaks.into_iter().enumerate() {
    shares[index % copies_made.len()].push(mutant);
  }
  let runs = copies_made
    .iter()
    .zip(shares)
    .map(|(copy, share)| run_share(budget, &probe, copy, share, timeout_ms, cx));
  let mut found = Measurement {
    caught: 0,
    ran: 0,
    planned: count(planned),
    survivors: Vec::new(),
    note: None,
  };
  for share in futures::future::join_all(runs).await {
    let share = share?;
    found.caught += share.caught;
    found.ran += share.ran;
    found.survivors.extend(share.survivors);
    found.note = found.note.or(share.note);
  }
  found
    .survivors
    .sort_by(|a, b| (&a.path, a.line).cmp(&(&b.path, b.line)));
  found.survivors.truncate(MAX_SURVIVORS);
  Ok(found)
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn the_check_s_files_are_never_broken() {
    let protected = vec!["checks/run.sh".to_owned()];
    assert_eq!(
      [
        "src/lib.rs",
        "checks/run.sh",
        "tests/api.rs",
        "pkg/test_math.py",
        "web/app.test.ts",
        "web/app.spec.js",
        "go/math_test.go",
        "proof/area/law.bend",
        "LAWS.bend",
        "bend/model.bend",
      ]
      .map(|path| check_file(path, &protected)),
      [false, true, true, true, true, true, true, true, true, false]
    );
  }

  #[test]
  fn a_break_replaces_its_line_and_keeps_the_endings() {
    let mutant = Mutant {
      path: "a.py".to_owned(),
      line: 2,
      text: "    pass".to_owned(),
      change: "line dropped".to_owned(),
    };
    assert_eq!(
      broken_text("def f():\r\n    x = 1\r\n    return x\n", &mutant),
      "def f():\r\n    pass\r\n    return x\n"
    );
  }

  #[test]
  fn a_break_runs_at_most_the_check_s_limit() {
    assert_eq!(
      [
        break_timeout(1000, 600_000),
        break_timeout(100_000, 600_000),
        break_timeout(400_000, 600_000),
        break_timeout(0, 5000),
      ],
      [10_000, 305_000, 600_000, 5000]
    );
  }
}
