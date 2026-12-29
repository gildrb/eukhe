use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::{Duration, Instant};

use eukhe_types::daemon::agent_tree::{CheckOutcome, CheckPhase};
use serde::{Deserialize, Serialize};
use tokio::io::AsyncReadExt;
use tokio::process::Command;

use super::stamp::{TreeStamp, WorkspaceDrift};
use eukhe_platform::subprocess::{signal_process_group, Signal};

const OUTPUT_TAIL_BYTES: usize = 16 * 1024;

const VERDICT_LINES: usize = 3;

const LINE_CHARS: usize = 200;

pub(crate) const PROGRESS_EVERY: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckConfig {
  pub command: Option<String>,
  pub timeout: Duration,
  pub progress_every: Duration,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", tag = "kind")]
pub enum CheckRun {
  None,
  Pending,
  NotRun {
    error: String,
  },
  Ran {
    command: String,
    outcome: CheckOutcome,
    output: String,
    duration_ms: u64,
    #[serde(default = "WorkspaceDrift::unrecorded")]
    workspace: WorkspaceDrift,
  },
}

impl CheckRun {
  #[must_use]
  pub fn text(&self) -> String {
    match self {
      CheckRun::None => "Check: none configured or detected.".to_owned(),
      CheckRun::Pending => "Check: runs after the integration; its result follows.".to_owned(),
      CheckRun::NotRun { error } => format!("Check: did not run: {error}."),
      CheckRun::Ran {
        command,
        outcome,
        output,
        duration_ms,
        workspace,
      } => {
        let (seconds, tenths) = (duration_ms / 1000, duration_ms % 1000 / 100);
        let lines = if matches!(outcome, CheckOutcome::Passed) {
          Vec::new()
        } else {
          last_lines(output, VERDICT_LINES)
        };
        let verdict = outcome.verdict();
        let mut text = if lines.is_empty() {
          format!("Check `{command}`: {verdict} in {seconds}.{tenths} s.")
        } else {
          format!(
            "Check `{command}`: {verdict} in {seconds}.{tenths} s; last lines: {}.",
            lines.join(" | ")
          )
        };
        if let Some(drift) = workspace.text("the check") {
          text.push('\n');
          text.push_str(&drift);
        }
        if !output.is_empty() {
          text.push('\n');
          text.push_str(output);
        }
        text
      }
    }
  }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckReport {
  pub command: String,
  pub elapsed_ms: u64,
  pub phase: CheckPhase,
}

fn last_lines(output: &str, count: usize) -> Vec<String> {
  let mut lines: Vec<String> = output
    .lines()
    .rev()
    .map(str::trim)
    .filter(|line| !line.is_empty())
    .take(count)
    .map(|line| line.chars().take(LINE_CHARS).collect())
    .collect();
  lines.reverse();
  lines
}

#[tracing::instrument(skip(touched, report))]
pub async fn run_check(
  dir: &Path,
  touched: &[PathBuf],
  config: &CheckConfig,
  report: &(dyn Fn(CheckReport) + Sync),
) -> CheckRun {
  let Some(command) = config.command.clone().or_else(|| detect(dir, touched)) else {
    return CheckRun::None;
  };
  let before = TreeStamp::take(dir).await;
  let started = Instant::now();
  let (outcome, output) = run(dir, &command, config, started, report).await;
  let duration_ms = whole_ms(started.elapsed());
  let workspace = before.drift(&TreeStamp::take(dir).await);
  report(CheckReport {
    command: command.clone(),
    elapsed_ms: duration_ms,
    phase: CheckPhase::Ended {
      outcome: outcome.clone(),
      last_lines: last_lines(&output, VERDICT_LINES),
    },
  });
  CheckRun::Ran {
    command,
    outcome,
    output,
    duration_ms,
    workspace,
  }
}

fn whole_ms(elapsed: Duration) -> u64 {
  u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX)
}

pub(super) fn detect(dir: &Path, touched: &[PathBuf]) -> Option<String> {
  let relative: Vec<&Path> = touched
    .iter()
    .map(|path| path.strip_prefix(dir).unwrap_or(path))
    .collect();
  let crates: BTreeSet<String> = relative
    .iter()
    .filter_map(|path| nearest(dir, path, |at| crate_name(&at.join("Cargo.toml"))))
    .map(|(_, name)| name)
    .collect();
  let packages: BTreeSet<PathBuf> = relative
    .iter()
    .filter_map(|path| nearest_with(dir, path, "package.json"))
    .collect();
  let projects: BTreeSet<PathBuf> = relative
    .iter()
    .filter_map(|path| nearest_with(dir, path, "pyproject.toml"))
    .collect();
  let mut steps = Vec::new();
  if !crates.is_empty() {
    let args: Vec<String> = crates
      .iter()
      .map(|name| format!("-p {}", quote(name)))
      .collect();
    steps.push(format!("cargo test {}", args.join(" ")));
  }
  steps.extend(packages.iter().map(|package| {
    if package.as_os_str().is_empty() {
      "npm test".to_owned()
    } else {
      format!("npm --prefix {} test", quote(&package.to_string_lossy()))
    }
  }));
  if !projects.is_empty() {
    let tests: BTreeSet<PathBuf> = relative
      .iter()
      .filter(|path| is_python_test(path))
      .filter_map(|path| path.parent().map(Path::to_path_buf))
      .collect();
    let targets = if tests.is_empty() { projects } else { tests };
    let args: Vec<String> = targets
      .iter()
      .map(|target| {
        let name = target.to_string_lossy();
        if name.is_empty() {
          ".".to_owned()
        } else {
          quote(&name)
        }
      })
      .collect();
    steps.push(format!("python -m pytest {}", args.join(" ")));
  }
  (!steps.is_empty()).then(|| steps.join(" && "))
}

fn nearest<T>(dir: &Path, path: &Path, found: impl Fn(&Path) -> Option<T>) -> Option<(PathBuf, T)> {
  path
    .ancestors()
    .skip(1)
    .find_map(|at| found(&dir.join(at)).map(|value| (at.to_path_buf(), value)))
}

fn nearest_with(dir: &Path, path: &Path, name: &str) -> Option<PathBuf> {
  nearest(dir, path, |at| at.join(name).is_file().then_some(())).map(|(at, ())| at)
}

fn crate_name(manifest: &Path) -> Option<String> {
  let text = fs::read_to_string(manifest).ok()?;
  let document: toml::Table = text.parse().ok()?;
  document
    .get("package")?
    .get("name")?
    .as_str()
    .map(str::to_owned)
}

fn is_python_test(path: &Path) -> bool {
  let is_python = path.extension().is_some_and(|extension| extension == "py");
  let name = path
    .file_name()
    .map_or_default(|name| name.to_string_lossy());
  is_python
    && (name.starts_with("test_")
      || name.ends_with("_test.py")
      || path.components().any(|part| part.as_os_str() == "tests"))
}

fn quote(text: &str) -> String {
  format!("'{}'", text.replace('\'', r"'\''"))
}

async fn run(
  dir: &Path,
  command: &str,
  config: &CheckConfig,
  started: Instant,
  report: &(dyn Fn(CheckReport) + Sync),
) -> (CheckOutcome, String) {
  let trust = super::tool_env(dir);
  let spawned = Command::new("sh")
    .arg("-c")
    .arg(format!("exec 2>&1\n{command}"))
    .current_dir(dir)
    .stdin(Stdio::null())
    .stdout(Stdio::piped())
    .stderr(Stdio::null())
    .process_group(0)
    .kill_on_drop(true)
    .envs(trust)
    .spawn();
  let mut child = match spawned {
    Ok(child) => child,
    Err(error) => {
      return (
        CheckOutcome::Failed { code: None },
        format!("sh did not start: {error}"),
      )
    }
  };
  let Some(stdout) = child.stdout.take() else {
    return (
      CheckOutcome::Failed { code: None },
      "sh has no output pipe".to_owned(),
    );
  };
  let running = |tail: &[u8]| {
    report(CheckReport {
      command: command.to_owned(),
      elapsed_ms: whole_ms(started.elapsed()),
      phase: CheckPhase::Running {
        last_line: last_lines(&String::from_utf8_lossy(tail), 1).pop(),
      },
    });
  };
  running(&[]);
  let mut tail = Vec::new();
  let ended = tokio::time::timeout(config.timeout, async {
    keep_tail(stdout, &mut tail, config.progress_every, running).await?;
    child.wait().await
  })
  .await;
  let outcome = match ended {
    Ok(Ok(status)) => {
      let code = status.code();
      if code == Some(0) {
        CheckOutcome::Passed
      } else {
        CheckOutcome::Failed { code }
      }
    }
    Ok(Err(error)) => {
      tail.extend_from_slice(format!("\nreading the check failed: {error}").as_bytes());
      CheckOutcome::Failed { code: None }
    }
    Err(_elapsed) => {
      if let Some(group) = child.id().and_then(|pid| i32::try_from(pid).ok()) {
        let _gone = signal_process_group(group, Signal::Kill);
      }
      let _reaped = child.wait().await;
      CheckOutcome::TimedOut
    }
  };
  let start = tail.len().saturating_sub(OUTPUT_TAIL_BYTES);
  (
    outcome,
    String::from_utf8_lossy(&tail[start..]).into_owned(),
  )
}

async fn keep_tail(
  mut reader: impl tokio::io::AsyncRead + Unpin,
  tail: &mut Vec<u8>,
  every: Duration,
  tick: impl Fn(&[u8]),
) -> std::io::Result<()> {
  let mut ticks = tokio::time::interval_at(tokio::time::Instant::now() + every, every);
  ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
  let mut chunk = [0u8; 8192];
  loop {
    tokio::select! {
        read = reader.read(&mut chunk) => {
            let read = read?;
            if read == 0 {
                return Ok(());
            }
            tail.extend_from_slice(&chunk[..read]);
            if tail.len() > 2 * OUTPUT_TAIL_BYTES {
                tail.drain(..tail.len() - OUTPUT_TAIL_BYTES);
            }
        }
        _ = ticks.tick() => tick(tail),
    }
  }
}
