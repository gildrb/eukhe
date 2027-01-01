use std::io::{Read as _, Seek as _, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use anyhow::Context as _;
use eukhe_bend::rules::autoresearch::{
  Config, Direction, Effect, Event, Metric, Mode, RunRow, RunState, Snapshot, Status,
};
use eukhe_shell::Steps;
use serde_json::{json, Value};

use super::erasure::Measured;
use super::git::{self, ensure_branch, Branch, Workspace};
use super::runner::{self, RunEnd, TIMEOUT_EXIT};
use super::store::Durability;
use super::{Autoresearch, Session};

const TAIL_LINES: usize = 10;
const TAIL_BYTES: usize = 4096;
const STATE_FILE_BYTES: usize = 4 << 20;

const STATE_RUNS: usize = 20;

const IDEAS: &str = "## Ideas";

const CONSTRAINTS: &str = "## Constraints";

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Reply {
  pub(crate) value: Value,
  pub(crate) mode: Mode,
  pub(crate) started: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct InitArgs {
  pub(crate) name: String,
  pub(crate) metric: String,
  pub(crate) goal: Option<String>,
  pub(crate) unit: String,
  pub(crate) direction: Direction,
  pub(crate) secondary: Vec<String>,
  pub(crate) scope: Vec<String>,
  pub(crate) off_limits: Vec<String>,
  pub(crate) constraints: Vec<String>,
  pub(crate) max_iterations: Option<u32>,
  pub(crate) new_segment: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LogArgs {
  pub(crate) status: Status,
  pub(crate) description: String,
  pub(crate) justification: Option<String>,
  pub(crate) flags: Vec<(u32, String)>,
}

impl Autoresearch {
  async fn branch_session(&self, goal: &str) -> anyhow::Result<(Branch, Session)> {
    let workspace = Workspace::of(&self.cwd).await?;
    let branch = ensure_branch(&workspace, Some(goal), &today()?).await?;
    Ok((branch, self.session().await?))
  }

  /// # Errors
  pub(crate) async fn init(&self, args: InitArgs) -> anyhow::Result<Reply> {
    let goal_hint = args.goal.as_deref().unwrap_or(&args.name);
    let (branch, mut session) = self.branch_session(goal_hint).await?;
    let protected = session.workspace.protected().await?;
    let harness = runner::discover(&session.workspace.root);
    if protected {
      Measured::capture(&session.workspace, harness)
        .await?
        .require_baseline(&session.workspace)
        .await?;
    }
    let previous = session.snapshot()?.config;
    let goal = args
      .goal
      .or_else(|| previous.map(|config| config.goal))
      .unwrap_or_else(|| args.name.clone());
    let config = Config {
      name: args.name,
      goal: goal.clone(),
      metric: args.metric,
      unit: args.unit,
      direction: args.direction,
      secondary: args.secondary,
      scope: args.scope,
      off_limits: args.off_limits,
      max_iterations: args.max_iterations,
    };
    session.accept(
      &Event::Init {
        config,
        new_segment: args.new_segment,
        harness: harness.is_some(),
      },
      Durability::Synced,
    )?;
    let git = match (
      &session.workspace.repo,
      session.workspace.on_autoresearch_branch(),
    ) {
      (Some(_), _) if protected => json!("clean baseline; nothing committed"),
      (Some(repo), true) => outcome_of(
        repo
          .commit_all(&format!(
            "autoresearch: harness\n\nBenchmark entrypoint: {}\nGoal: {goal}",
            harness.unwrap_or(runner::ROOT).script
          ))
          .await,
      ),
      (Some(_), false) => json!("not on an autoresearch/* branch: nothing committed"),
      (None, _) => Value::Null,
    };
    let notes_path = session.opened()?.store.notes_path();
    if !args.constraints.is_empty() {
      let notes = read_notes(&notes_path)?;
      write_state(
        &notes_path,
        &set_section(&notes, CONSTRAINTS, &bullets(&args.constraints)),
      )?;
    }
    let snapshot = session.snapshot()?;
    Ok(Reply {
      value: json!({
          "branch": branch.line(),
          "git": git,
          "state": snapshot_json(&snapshot),
      }),
      mode: snapshot.mode,
      started: true,
    })
  }

  /// # Errors
  pub(crate) async fn run(
    &self,
    timeout: Duration,
    steps: Arc<impl Steps + Send + 'static>,
  ) -> anyhow::Result<Reply> {
    let mut session = self.session().await?;
    let before = session.snapshot()?;
    let started = before.runs.len();
    let harness = runner::discover(&session.workspace.root);
    let measured = if session.workspace.protected().await? {
      let measured = Measured::capture(&session.workspace, harness).await?;
      anyhow::ensure!(harness.is_some(), "missing protected benchmark harness");
      if before.baseline.is_none() {
        measured.require_baseline(&session.workspace).await?;
      }
      Some(measured)
    } else {
      None
    };
    let run = u32::try_from(started)
      .ok()
      .and_then(|count| count.checked_add(1))
      .context("too many runs")?;
    session.accept(&Event::Start { run }, Durability::Synced)?;
    let dir = session.opened()?.store.run_dir(run)?;
    let log = dir.join("benchmark.log");
    let gate = (self.gate)();
    let root = session.workspace.root.clone();
    // On ordinary branches, a removed harness still produces the root script's shell failure.
    let harness = harness.unwrap_or(runner::ROOT);
    let end = runner::run(gate, steps, root, harness, &log, timeout, |text| {
      session
        .accept(&Event::Line { text }, Durability::Buffered)
        .map(drop)
    })
    .await?;
    let (exit_code, timed_out, refused) = match end {
      RunEnd::Exited(code) => (Some(code), false, None),
      RunEnd::TimedOut => (Some(TIMEOUT_EXIT), true, None),
      RunEnd::Refused(text) => (None, false, Some(text)),
    };
    if let Some(exit_code) = exit_code {
      if let Some(measured) = measured {
        measured.unchanged(&session.workspace).await?;
        write_state(
          &dir.join("measured.json"),
          &serde_json::to_string(&measured)?,
        )?;
      }
      session.accept(
        &Event::Finish {
          exit_code,
          timed_out,
        },
        Durability::Synced,
      )?;
    }
    let snapshot = session.snapshot()?;
    let row = snapshot.runs.iter().find(|row| row.id == run);
    Ok(Reply {
      value: json!({
          "run": row.map(row_json),
          "exit_code": exit_code,
          "timed_out": timed_out,
          "refused": refused,
          "tail": tail(&log)?,
          "log": log.display().to_string(),
          "config": snapshot.config.as_ref().map(config_json),
          "baseline": metric(snapshot.baseline.as_ref()),
          "best": metric(snapshot.best.as_ref()),
      }),
      mode: snapshot.mode,
      started: false,
    })
  }

  /// # Errors
  pub(crate) async fn log(&self, args: LogArgs) -> anyhow::Result<Reply> {
    let mut session = self.session().await?;
    let mut flagged = Vec::with_capacity(args.flags.len());
    for (run, reason) in args.flags {
      session.accept(&Event::Flag { run, reason }, Durability::Synced)?;
      flagged.push(run);
    }
    let before = session.snapshot()?;
    let protected = session.workspace.protected().await?;
    let changed = match &session.workspace.repo {
      Some(repo) if protected => repo.protected_dirty_paths().await?,
      Some(repo) => repo.dirty_paths().await?,
      None => Vec::new(),
    };
    let deviated = before
      .config
      .as_ref()
      .map_or_default(|config| git::deviations(&changed, &config.scope, &config.off_limits));
    let event = Event::Log {
      status: args.status,
      description: args.description.clone(),
      justification: args.justification,
      deviations: u32::try_from(deviated.len()).context("too many changed paths")?,
    };
    let pending = before
      .pending
      .and_then(|id| before.runs.iter().find(|row| row.id == id));
    let message = || -> anyhow::Result<String> {
      let metric = before
        .config
        .as_ref()
        .map_or("", |config| config.metric.as_str());
      let value = pending
        .and_then(|row| row.metric.as_ref())
        .map_or_else(|| "null".to_owned(), ToString::to_string);
      Ok(format!(
        "{}\n\nResult: {{\"status\":\"keep\",{}:{value}}}",
        args.description,
        serde_json::to_string(metric)?
      ))
    };
    let (outcome, git) = if protected && args.status == Status::Keep {
      let mut opened = session.slot.take().context("missing autoresearch store")?;
      let outcome = opened
        .lab
        .step(&event)?
        .map_err(|why| super::Refused(why.text))?;
      let dir = opened
        .store
        .run_dir(before.pending.context("no measured run")?)?;
      let evidence = read_state(&dir.join("measured.json"))?
        .context("missing protected run evidence; rerun the benchmark")?;
      let measured: Measured = serde_json::from_str(&evidence)?;
      let result = measured
        .keep(
          &session.workspace,
          self.gate_script.as_deref(),
          before.baseline.is_none(),
          &message()?,
        )
        .await?;
      opened.store.append(&event, Durability::Synced)?;
      *session.slot = Some(opened);
      (outcome, json!(result))
    } else {
      let outcome = session.accept(&event, Durability::Synced)?;
      let git = match (outcome.effect, &session.workspace.repo) {
        (Effect::Nothing, _) => Value::Null,
        (Effect::Commit | Effect::Reset, None) => json!("not in a git repository: nothing committed or reset"),
        (Effect::Commit, Some(repo)) => outcome_of(repo.commit_all(&message()?).await),
        (Effect::Reset, Some(_)) if protected => json!("protected work tree preserved"),
        (Effect::Reset, Some(repo)) if session.workspace.on_autoresearch_branch() => outcome_of(repo.reset().await),
        (Effect::Reset, Some(_)) => json!("not on an autoresearch/* branch: the tree was not reset; revert the run's changes yourself"),
      };
      (outcome, git)
    };
    let snapshot = session.snapshot()?;
    let row = before
      .pending
      .and_then(|id| snapshot.runs.iter().find(|row| row.id == id));
    Ok(Reply {
      value: json!({
          "run": row.map(row_json),
          "flagged": flagged,
          "deviations": deviated,
          "git": git,
          "stopped": outcome.stopped,
          "state": snapshot_json(&snapshot),
      }),
      mode: snapshot.mode,
      started: false,
    })
  }

  /// # Errors
  pub(crate) async fn flag(&self, run: u32, reason: String) -> anyhow::Result<Reply> {
    self.session().await?.update(&Event::Flag { run, reason })
  }

  /// # Errors
  pub(crate) async fn notes(
    &self,
    body: Option<String>,
    idea: Option<String>,
  ) -> anyhow::Result<Reply> {
    let mut session = self.session().await?;
    let path = session.opened()?.store.notes_path();
    let mut notes = if let Some(body) = body {
      body
    } else {
      read_notes(&path)?
    };
    if let Some(idea) = idea {
      notes = add_idea(&notes, &idea);
    }
    write_state(&path, &notes)?;
    let mode = session.snapshot()?.mode;
    Ok(Reply {
      value: json!({ "notes": notes }),
      mode,
      started: false,
    })
  }

  /// # Errors
  pub(crate) async fn state(&self) -> anyhow::Result<Reply> {
    let mut session = self.session().await?;
    let snapshot = session.snapshot()?;
    let opened = session.opened()?;
    let notes = read_notes(&opened.store.notes_path())?;
    let store = opened.store.dir().display().to_string();
    Ok(Reply {
      value: json!({
          "root": session.workspace.root.display().to_string(),
          "branch": session.workspace.branch,
          "harness": runner::discover(&session.workspace.root).is_some(),
          "store": store,
          "notes": notes,
          "state": snapshot_json(&snapshot),
      }),
      mode: snapshot.mode,
      started: false,
    })
  }

  /// # Errors
  pub(crate) async fn snapshot(&self) -> anyhow::Result<Snapshot> {
    self.session().await?.snapshot()
  }

  /// # Errors
  pub(crate) async fn view(&self) -> anyhow::Result<(Snapshot, Option<String>)> {
    let mut session = self.session().await?;
    let snapshot = session.snapshot()?;
    Ok((snapshot, session.workspace.branch))
  }

  /// # Errors
  pub(crate) async fn set_mode(&self, mode: Mode) -> anyhow::Result<Reply> {
    self.session().await?.update(&Event::SetMode(mode))
  }

  pub(super) async fn stop(&self) -> anyhow::Result<Reply> {
    let mut session = self.session().await?;
    anyhow::ensure!(
      session.workspace.protected().await?,
      "only protected erasure loops can stop through the kernel"
    );
    let state = session.snapshot()?;
    anyhow::ensure!(
      !state
        .runs
        .iter()
        .any(|row| Some(row.id) == state.pending && row.state == RunState::Finished),
      "log the finished pending run before stopping"
    );
    session.update(&Event::SetMode(Mode::Off))
  }

  /// # Errors
  pub(crate) async fn begin(&self, goal: &str) -> anyhow::Result<Branch> {
    let (branch, mut session) = self.branch_session(goal).await?;
    session.accept(&Event::SetMode(Mode::On), Durability::Synced)?;
    Ok(branch)
  }

  /// # Errors
  pub(crate) async fn clear(&self) -> anyhow::Result<PathBuf> {
    let mut session = self.session().await?;
    session.accept(&Event::SetMode(Mode::Off), Durability::Synced)?;
    let dir = session.opened()?.store.dir().to_path_buf();
    *session.slot = None;
    let millis = SystemTime::now()
      .duration_since(SystemTime::UNIX_EPOCH)
      .map_or(0, |elapsed| elapsed.as_millis());
    let mut aside = dir.clone().into_os_string();
    aside.push(format!(".cleared-{millis}"));
    let aside = PathBuf::from(aside);
    std::fs::rename(&dir, &aside)
      .with_context(|| format!("could not move {} aside", dir.display()))?;
    Ok(aside)
  }
}

impl Session {
  fn update(&mut self, event: &Event) -> anyhow::Result<Reply> {
    let started = matches!(event, Event::SetMode(Mode::On));
    self.accept(event, Durability::Synced)?;
    let snapshot = self.snapshot()?;
    Ok(Reply {
      value: json!({ "state": snapshot_json(&snapshot) }),
      mode: snapshot.mode,
      started,
    })
  }
}

fn today() -> anyhow::Result<String> {
  let now = eukhe_platform::local_time(SystemTime::now())?;
  Ok(format!("{:04}{:02}{:02}", now.year, now.month, now.day))
}

fn outcome_of(result: anyhow::Result<String>) -> Value {
  Value::String(result.unwrap_or_else(|error| format!("failed: {error:#}")))
}

fn metric(value: Option<&Metric>) -> Value {
  value.map_or(Value::Null, |value| json!(value.to_string()))
}

pub(super) fn direction_name(direction: Direction) -> &'static str {
  match direction {
    Direction::Lower => "lower",
    Direction::Higher => "higher",
  }
}

pub(super) fn mode_name(mode: Mode) -> &'static str {
  match mode {
    Mode::On => "on",
    Mode::Off => "off",
  }
}

fn row_json(row: &RunRow) -> Value {
  let (status, abandoned, finished) = match row.state {
    RunState::Running => (None, false, false),
    RunState::Finished => (None, false, true),
    RunState::Logged { status } => (Some(status), false, true),
    RunState::Abandoned { finished } => (None, true, finished),
  };
  json!({
      "id": row.id,
      "segment": row.segment,
      "status": status,
      "abandoned": abandoned,
      "finished": finished,
      "passed": row.passed,
      "flagged": row.flagged,
      "metric": metric(row.metric.as_ref()),
      "metrics": row
          .metrics
          .iter()
          .map(|(name, value)| json!([name, value.to_string()]))
          .collect::<Vec<_>>(),
      "description": row.description,
  })
}

fn config_json(config: &Config) -> Value {
  json!({
      "name": config.name,
      "goal": config.goal,
      "metric": config.metric,
      "unit": config.unit,
      "direction": direction_name(config.direction),
      "secondary": config.secondary,
      "scope": config.scope,
      "off_limits": config.off_limits,
      "max_iterations": config.max_iterations,
  })
}

fn snapshot_json(snapshot: &Snapshot) -> Value {
  let segment = snapshot
    .runs
    .iter()
    .filter(|row| row.segment == snapshot.segment);
  let count = segment.clone().count();
  let shown = segment.skip(count.saturating_sub(STATE_RUNS));
  json!({
      "config": snapshot.config.as_ref().map(config_json),
      "segment": snapshot.segment,
      "mode": mode_name(snapshot.mode),
      "pending": snapshot.pending,
      "baseline": metric(snapshot.baseline.as_ref()),
      "best": metric(snapshot.best.as_ref()),
      "logged": snapshot.logged_in_segment,
      "confidence_tenths": snapshot.confidence_tenths,
      "runs": shown.map(row_json).collect::<Vec<_>>(),
      "runs_in_segment": count,
      "runs_total": snapshot.runs.len(),
  })
}

fn tail(log: &Path) -> anyhow::Result<String> {
  let mut file =
    std::fs::File::open(log).with_context(|| format!("could not read {}", log.display()))?;
  let length = file.metadata()?.len();
  let count = TAIL_BYTES.min(usize::try_from(length).unwrap_or(usize::MAX));
  file.seek(SeekFrom::Start(length - count as u64))?;
  let mut bytes = [0; TAIL_BYTES];
  file.read_exact(&mut bytes[..count])?;
  let text = String::from_utf8_lossy(&bytes[..count]);
  let lines: Vec<&str> = text.lines().collect();
  Ok(lines[lines.len().saturating_sub(TAIL_LINES)..].join("\n"))
}

fn read_state(path: &Path) -> anyhow::Result<Option<String>> {
  let Some(file) = eukhe_platform::fs::missing(std::fs::File::open(path))
    .with_context(|| format!("could not open {}", path.display()))?
  else {
    return Ok(None);
  };
  let mut text = String::new();
  file
    .take(STATE_FILE_BYTES as u64 + 1)
    .read_to_string(&mut text)
    .with_context(|| format!("could not read {}", path.display()))?;
  check_size(path, &text)?;
  Ok(Some(text))
}

fn check_size(path: &Path, text: &str) -> anyhow::Result<()> {
  anyhow::ensure!(
    text.len() <= STATE_FILE_BYTES,
    "{} exceeds {STATE_FILE_BYTES} bytes",
    path.display()
  );
  Ok(())
}

fn read_notes(path: &Path) -> anyhow::Result<String> {
  Ok(read_state(path)?.unwrap_or_default())
}

fn write_state(path: &Path, text: &str) -> anyhow::Result<()> {
  check_size(path, text)?;
  std::fs::write(path, text).with_context(|| format!("could not write {}", path.display()))
}

fn bullets(items: &[String]) -> String {
  items.iter().fold(String::new(), |mut out, item| {
    out.push_str("- ");
    out.push_str(item);
    out.push('\n');
    out
  })
}

fn add_idea(notes: &str, idea: &str) -> String {
  let current = section(notes, IDEAS).unwrap_or_default();
  set_section(notes, IDEAS, &format!("{current}- {}\n", idea.trim()))
}

fn section(notes: &str, heading: &str) -> Option<String> {
  let (start, end) = section_bounds(notes, heading)?;
  let body = &notes[start..end];
  Some(
    body
      .strip_prefix(heading)?
      .trim_start_matches('\n')
      .to_owned(),
  )
}

fn set_section(notes: &str, heading: &str, body: &str) -> String {
  let block = format!("{heading}\n\n{body}");
  match section_bounds(notes, heading) {
    Some((start, end)) => {
      let rest = &notes[end..];
      let gap = if rest.is_empty() { "" } else { "\n" };
      format!("{}{block}{gap}{rest}", &notes[..start])
    }
    None if notes.trim().is_empty() => block,
    None => format!("{}\n\n{block}", notes.trim_end()),
  }
}

fn section_bounds(notes: &str, heading: &str) -> Option<(usize, usize)> {
  let mut offset = 0;
  let mut start = None;
  for line in notes.split_inclusive('\n') {
    let title = line.trim_end();
    match start {
      None if title == heading => start = Some(offset),
      Some(begin) if title.starts_with("## ") => return Some((begin, offset)),
      Some(_) | None => {}
    }
    offset += line.len();
  }
  start.map(|begin| (begin, notes.len()))
}

#[cfg(test)]
#[path = "ops_tests.rs"]
mod tests;
