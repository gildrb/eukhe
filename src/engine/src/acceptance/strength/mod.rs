mod attack;
mod changes;
mod mutants;
mod scratch;

use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use eukhe_bend::rules::verify::Verdict;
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
use super::workspace::regular_file;
use crate::budget::{BudgetGate, ToolOutcome};
use crate::orchestration::autonomous::config::run_gate_command;

pub(crate) const MAX_BREAKS: usize = 24;
const MAX_SURVIVORS: usize = 8;
const MAX_COPIES: usize = 4;
const MAX_SOURCE_BYTES: u64 = 4 << 20;
const MAX_LINE_BYTES: usize = 2048;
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

fn source_text(path: &Path) -> Result<String, String> {
  let file =
    regular_file(path).map_err(|error| format!("cannot read {}: {error}", path.display()))?;
  let mut text = String::new();
  file
    .take(MAX_SOURCE_BYTES + 1)
    .read_to_string(&mut text)
    .map_err(|error| format!("cannot read {}: {error}", path.display()))?;
  if text.len() as u64 > MAX_SOURCE_BYTES {
    return Err(format!(
      "{} exceeds {MAX_SOURCE_BYTES} bytes; split the file before checking strength",
      path.display()
    ));
  }
  Ok(text)
}

fn changed_files(
  workspace: &Path,
  baseline: Option<&str>,
  protected: &[String],
) -> Result<Vec<changes::Changed>, String> {
  let mut files = changes::changed_lines(workspace, baseline).map_err(changes::Unknown::text)?;
  files.retain(|file| !check_file(&file.path, protected));
  Ok(files)
}

fn changed_code<'a>(
  workspace: &'a Path,
  baseline: Option<&str>,
  protected: &[String],
) -> Result<impl Iterator<Item = Result<(changes::Changed, String), String>> + 'a, String> {
  Ok(
    changed_files(workspace, baseline, protected)?
      .into_iter()
      .map(move |file| source_text(&workspace.join(&file.path)).map(|text| (file, text))),
  )
}

fn plan(
  workspace: &Path,
  baseline: Option<&str>,
  protected: &[String],
  seed: u64,
) -> Result<(Scratch, Vec<Mutant>), String> {
  let no_breaks = || "the task changed no line of code that eukhe can break".to_owned();
  let files = changed_files(workspace, baseline, protected)?;
  if files.is_empty() {
    return Err(no_breaks());
  }
  let snapshot = scratch::copy(workspace).map_err(copy_error)?;
  let mut sample = mutants::Sample::default();
  'files: for file in files {
    let text = source_text(&snapshot.root().join(&file.path))?;
    let Some(lang) = mutants::Lang::of(&file.path, &text) else {
      continue;
    };
    let mut ranges = file.lines.as_deref().unwrap_or_default();
    for (number, line) in (1_u32..).zip(text.lines()) {
      if lang == mutants::Lang::Rust && line.trim() == "#[cfg(test)]" {
        break;
      }
      if file.lines.is_some() {
        while ranges.first().is_some_and(|range| range.end <= number) {
          ranges = &ranges[1..];
        }
        let Some(range) = ranges.first() else {
          break;
        };
        if number < range.start {
          continue;
        }
      }
      if line.len() > MAX_LINE_BYTES {
        return Err(format!(
          "{}:{number} exceeds {MAX_LINE_BYTES} bytes; split the line before checking strength",
          file.path
        ));
      }
      if sample.add(mutants::of_line(lang, &file.path, number, line), seed) {
        break 'files;
      }
    }
  }
  let breaks = sample.finish();
  if breaks.is_empty() {
    return Err(no_breaks());
  }
  Ok((snapshot, breaks))
}

enum Outcome {
  Caught,
  Survived,
  NotRun(String),
}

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
        await_with_context(run_gate_command(command, dir, Some(timeout_ms)), &cx)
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
  Ok(match ran.verdict(pass, None)? {
    Verdict::Confirmed => Outcome::Survived,
    Verdict::Refuted => Outcome::Caught,
    Verdict::Broken | Verdict::Unjudged => {
      Outcome::NotRun(format!("a break's run {}", ran.summary))
    }
  })
}

#[derive(Default)]
struct Share {
  caught: u64,
  ran: u64,
  survivors: Vec<Survivor>,
  note: Option<String>,
}

async fn run_share(
  budget: &Arc<BudgetGate>,
  probe: &Probe,
  snapshot: &Arc<Scratch>,
  breaks: Vec<Mutant>,
  timeout_ms: u64,
  cx: &Context,
) -> SessionResult<Share> {
  let mut share = Share::default();
  for mutant in breaks {
    let copy = match fresh_copy(snapshot, cx).await? {
      Ok(copy) => copy,
      Err(note) => {
        share.note = Some(note);
        break;
      }
    };
    let path = copy.root().join(&mutant.path);
    let original = source_text(&path).map_err(SessionError::error)?;
    let broken = broken_text(&original, &mutant);
    if let Err(error) = std::fs::write(&path, broken) {
      share.note = Some(format!("{} could not be broken: {error}", mutant.path));
      break;
    }
    let ended = match run_check(budget, &probe.command, copy.root(), timeout_ms, cx).await? {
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

fn copy_error(error: impl std::fmt::Display) -> String {
  format!("a scratch copy of the workspace could not be made: {error}")
}

async fn blocking<T: Send + 'static>(
  cx: &Context,
  work: impl FnOnce() -> T + Send + 'static,
) -> SessionResult<T> {
  await_with_context(async move { tokio::task::spawn_blocking(work).await }, cx)
    .await
    .map_err(SessionError::Aborted)?
    .map_err(SessionError::other)
}

async fn fresh_copy(
  snapshot: &Arc<Scratch>,
  cx: &Context,
) -> SessionResult<Result<Scratch, String>> {
  let snapshot = Arc::clone(snapshot);
  blocking(cx, move || snapshot.fresh().map_err(copy_error)).await
}

async fn copy_of(workspace: &Path) -> Result<Scratch, String> {
  let workspace = workspace.to_path_buf();
  tokio::task::spawn_blocking(move || scratch::copy(&workspace))
    .await
    .map_err(copy_error)
    .and_then(|copied| copied.map_err(copy_error))
}

async fn measure(
  budget: &Arc<BudgetGate>,
  probe: Probe,
  cx: &Context,
) -> SessionResult<Measurement> {
  let (probe, planned) = blocking(cx, move || {
    let planned = plan(
      &probe.workspace,
      probe.baseline.as_deref(),
      &probe.protected,
      probe.at,
    );
    (probe, planned)
  })
  .await?;
  let (snapshot, breaks) = match planned {
    Err(note) => return Ok(Measurement::none(0, note)),
    Ok(plan) => plan,
  };
  let planned = breaks.len();
  let snapshot = Arc::new(snapshot);
  let first = match fresh_copy(&snapshot, cx).await? {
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
  drop(first);
  let workers = copies(planned);
  let mut shares: Vec<Vec<Mutant>> = vec![Vec::new(); workers];
  for (index, mutant) in breaks.into_iter().enumerate() {
    shares[index % workers].push(mutant);
  }
  let runs = shares
    .into_iter()
    .map(|share| run_share(budget, &probe, &snapshot, share, timeout_ms, cx));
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
#[path = "strength_tests.rs"]
mod tests;
