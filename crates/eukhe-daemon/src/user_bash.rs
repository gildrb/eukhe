use std::path::Path;
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;

use anyhow::Context;
use eukhe_chord::context::BACKGROUND_CONTEXT;
use eukhe_core::durable::jobs::{self, Job, JobEvent, JobKind, JobSpec, JobTable, Wait};
use eukhe_core::durable::rlm::{kernel_bash_activity, BashActivityAction, BashActivityRequest};
use eukhe_core::durable::{bash_entry_draft, BashEntryData};
use eukhe_durable::harness::types::WriteSubmissionDraft;
use eukhe_durable::harness::Truncation;
use eukhe_types::daemon::{BashRun, SessionEvent};
use eukhe_types::job::JobId;
use serde_json::{json, Value};
use tokio::io::{AsyncRead, AsyncReadExt};
use tokio_util::sync::CancellationToken;

use eukhe_core::durable::bounded_output::BoundedOutput;
use eukhe_types::output::OmittedOutput;

use crate::worker::{emit_worker_event_with, CommandResult, HostedSession, Worker};

pub(crate) struct UserBash {
  running: AtomicBool,
  awaited: AtomicUsize,
  abort_requested: AtomicBool,
  runs: std::sync::Mutex<Vec<Job>>,
}

impl UserBash {
  pub(crate) fn new() -> Self {
    Self {
      running: AtomicBool::new(false),
      awaited: AtomicUsize::new(0),
      abort_requested: AtomicBool::new(false),
      runs: std::sync::Mutex::new(Vec::new()),
    }
  }

  fn claim(&self) -> bool {
    let claimed = self
      .running
      .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
      .is_ok();
    if claimed {
      self.abort_requested.store(false, Ordering::SeqCst);
    }
    claimed
  }

  fn release(&self) {
    self.running.store(false, Ordering::SeqCst);
  }

  pub(crate) fn is_running(&self) -> bool {
    self.running.load(Ordering::SeqCst) || self.awaited.load(Ordering::SeqCst) > 0
  }

  pub(crate) fn begin_awaited(&self) -> AwaitedRun<'_> {
    self.awaited.fetch_add(1, Ordering::SeqCst);
    AwaitedRun { user_bash: self }
  }

  /// # Errors
  async fn start_run(
    &self,
    jobs: &JobTable,
    command: &str,
  ) -> Result<(Job, CancellationToken), BashSpawnError> {
    let record = jobs
      .record_start(
        JobId::new(format!("bash-{}", uuid::Uuid::new_v4().simple()))
          .expect("a simple uuid is a header-safe job id"),
        JobKind::UserBash,
        command.to_owned(),
      )
      .await
      .map_err(BashSpawnError::Record)?;
    let cancel = CancellationToken::new();
    let job = jobs.start(
      record,
      JobSpec {
        truncation: Truncation::default(),
        written: 0,
        kill: {
          let cancel = cancel.clone();
          Box::new(move |_| cancel.cancel())
        },
      },
    );
    lock(&self.runs).push(job.clone());
    Ok((job, cancel))
  }

  pub(crate) fn abort(&self) {
    self.abort_requested.store(true, Ordering::SeqCst);
    for job in lock(&self.runs).iter() {
      job.kill();
    }
  }
}

impl Worker {
  pub(crate) async fn handle_kernel_bash_activity(
    &self,
    action: BashActivityAction,
    payload: &Value,
  ) -> CommandResult {
    let hosted = self.ready_session()?;
    let activity_id = payload.get("activityId").and_then(Value::as_str);
    if action != BashActivityAction::List && activity_id.is_none_or(str::is_empty) {
      anyhow::bail!("activityId is required");
    }
    let lines = if action == BashActivityAction::Tail {
      match payload.get("lines") {
        None => 50,
        Some(value) => value
          .as_u64()
          .and_then(|lines| usize::try_from(lines).ok())
          .filter(|lines| (1..=200).contains(lines))
          .context("lines must be between 1 and 200")?,
      }
    } else {
      50
    };
    let main = hosted.main()?;
    let request = BashActivityRequest {
      action,
      activity_id: activity_id.map(str::to_string),
      lines,
    };
    let mut fields = kernel_bash_activity(hosted.deps(), main.id(), request).await?;
    if let Some(object) = fields.as_object_mut() {
      object.remove("event");
      object.remove("status");
      object.remove("reason");
      object.remove("id");
      object.remove("activityId");
      if let Some(activity_id) = activity_id {
        object.insert("id".to_string(), json!(activity_id));
      }
    }
    Ok(Some(fields))
  }

  pub(crate) async fn handle_execute_bash(&self, payload: &Value) -> CommandResult {
    let hosted = self.ready_session()?;
    let command = payload
      .get("command")
      .and_then(Value::as_str)
      .context("execute_bash requires a command")?;
    let admission = crate::worker::RunAdmission::try_enter(&self.core)?;
    if !self.user_bash.claim() {
      anyhow::bail!("A bash command is already running");
    }
    drop(admission);
    let exclude_from_context = payload
      .get("excludeFromContext")
      .and_then(Value::as_bool)
      .unwrap_or(false);
    let transient = payload
      .get("transient")
      .and_then(Value::as_bool)
      .unwrap_or(false);
    let run_id = payload.get("runId").and_then(Value::as_str);
    let request_id = bash_request_id(run_id);
    let run = BashRun {
      transient,
      run_id: run_id.map(str::to_owned),
    };
    self.emit_worker_event(SessionEvent::BashStart {
      command: command.to_owned(),
      exclude_from_context,
      run: run.clone(),
    });
    let core = Arc::clone(&self.core);
    let events = Arc::clone(&self.events);
    let session = self.session.clone();
    let user_bash = Arc::clone(&self.user_bash);
    let command = command.to_string();
    let agent_dir = self.config.agent_dir.clone();
    let started = user_bash.start_run(&hosted.deps().jobs, &command).await;
    tokio::spawn(async move {
      let outcome = match started {
        Ok((job, cancel)) => {
          let stream = OutputStream::shared(
            hosted.storage_dir(),
            Some((Arc::clone(&core), Arc::clone(&events))),
            job.clone(),
          );
          drop(hosted);
          let cwd = lock(&core).cwd.clone();
          let settings = eukhe_core::settings::SettingsManager::create(&cwd, &agent_dir);
          let prefix = settings.get_shell_command_prefix();
          let shell_path = settings.get_shell_path();
          run_bash(RunBash {
            command: &command,
            cwd: &cwd,
            prefix: prefix.as_deref(),
            shell_path: shell_path.as_deref(),
            user_bash: &user_bash,
            job,
            cancel,
            stream,
          })
          .await
        }
        Err(error) => Err(error),
      };
      let (result, error) = match outcome {
        Ok(result) => (result, None),
        Err(error) => (BashResult::default(), Some(error)),
      };
      if !transient {
        if let Some(hosted) = session.get() {
          let row = BashRow {
            command: &command,
            result: &result,
            exclude_from_context,
            request_id,
          };
          if let Err(error) = record_bash_result(&hosted, row).await {
            eprintln!("eukhe-daemon worker: recording the bash run failed: {error:#}");
          }
        }
      }
      user_bash.release();
      emit_worker_event_with(
        &core,
        &events,
        SessionEvent::BashEnd {
          exit_code: result.exit_code,
          cancelled: result.cancelled,
          output: result.output,
          omitted: result.omitted,
          artifact: result.artifact,
          error_message: error.as_ref().map(ToString::to_string),
          run,
        },
      );
    });
    Ok(None)
  }

  pub(crate) async fn handle_execute_bash_and_wait(&self, payload: &Value) -> CommandResult {
    let hosted = self.ready_session()?;
    let command = payload
      .get("command")
      .and_then(Value::as_str)
      .context("execute_bash_and_wait requires a command")?;
    let _admission = crate::worker::RunAdmission::enter(&self.core).await;
    self
      .user_bash
      .abort_requested
      .store(false, Ordering::SeqCst);
    let (cwd, prefix, shell_path) = {
      let cwd = lock(&self.core).cwd.clone();
      let settings = eukhe_core::settings::SettingsManager::create(&cwd, &self.config.agent_dir);
      let settings = settings.settings();
      (
        cwd,
        settings.shell_command_prefix.clone(),
        settings.shell_path.clone(),
      )
    };
    let request_id = bash_request_id(payload.get("runId").and_then(Value::as_str));
    let (job, cancel) = self
      .user_bash
      .start_run(&hosted.deps().jobs, command)
      .await?;
    let stream = OutputStream::shared(hosted.storage_dir(), None, job.clone());
    let job_id = job.id().clone();
    let mut run = {
      let user_bash = Arc::clone(&self.user_bash);
      let command = command.to_owned();
      let stream = Arc::clone(&stream);
      tokio::spawn(async move {
        let _awaited = user_bash.begin_awaited();
        run_bash(RunBash {
          command: &command,
          cwd: &cwd,
          prefix: prefix.as_deref(),
          shell_path: shell_path.as_deref(),
          user_bash: &user_bash,
          job,
          cancel,
          stream,
        })
        .await
      })
    };
    let budget = hosted.deps().blocking_budget();
    let result = match jobs::wait_until(tokio::time::Instant::now() + budget, &mut run).await {
      Wait::Settled(joined) => {
        settle_awaited_run(&hosted, &self.roster_pushes, command, request_id, joined).await?
      }
      Wait::Detached => {
        let roster_pushes = self.roster_pushes.clone();
        let command = command.to_owned();
        tokio::spawn(async move {
          if let Err(error) =
            settle_awaited_run(&hosted, &roster_pushes, &command, request_id, run.await).await
          {
            eprintln!("eukhe-daemon worker: a detached bash run: {error}");
          }
        });
        let (output, bounded) = stream.output.projection().await;
        let (omitted, artifact) = bounded.map_or((None, None), |diagnostic| {
          (diagnostic.omitted, diagnostic.artifact)
        });
        BashResult {
          output,
          exit_code: None,
          cancelled: false,
          omitted,
          artifact,
          detached: Some(DetachedRun {
            job: job_id,
            budget_ms: u64::try_from(budget.as_millis()).unwrap_or(u64::MAX),
          }),
        }
      }
    };
    Ok(Some(serde_json::to_value(&result).unwrap_or(Value::Null)))
  }

  pub(crate) fn handle_abort_bash(&self) -> CommandResult {
    self.ready_session()?;
    self.user_bash.abort();
    Ok(None)
  }
}

fn bash_request_id(run_id: Option<&str>) -> String {
  match run_id.filter(|run_id| !run_id.is_empty()) {
    Some(run_id) => format!("user-bash:{run_id}"),
    None => format!("user-bash:{}", uuid::Uuid::new_v4()),
  }
}

fn lock<T>(mutex: &std::sync::Mutex<T>) -> std::sync::MutexGuard<'_, T> {
  mutex
    .lock()
    .unwrap_or_else(std::sync::PoisonError::into_inner)
}

pub(crate) struct AwaitedRun<'a> {
  user_bash: &'a UserBash,
}

impl Drop for AwaitedRun<'_> {
  fn drop(&mut self) {
    self.user_bash.awaited.fetch_sub(1, Ordering::SeqCst);
  }
}

#[derive(Debug, Default, serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct BashResult {
  output: String,
  #[serde(skip_serializing_if = "Option::is_none")]
  exit_code: Option<i64>,
  cancelled: bool,
  #[serde(skip_serializing_if = "Option::is_none")]
  omitted: Option<OmittedOutput>,
  #[serde(skip_serializing_if = "Option::is_none")]
  artifact: Option<String>,
  #[serde(skip_serializing_if = "Option::is_none")]
  detached: Option<DetachedRun>,
}

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct DetachedRun {
  job: JobId,
  budget_ms: u64,
}

#[derive(Debug, thiserror::Error)]
enum BashSpawnError {
  #[error("Working directory does not exist: {cwd}\nCannot execute bash commands.")]
  MissingCwd { cwd: String },
  #[error("{source}")]
  Shell {
    #[source]
    source: anyhow::Error,
  },
  #[error(transparent)]
  Spawn(#[from] std::io::Error),
  #[error("the bash job's start could not be recorded: {0}")]
  Record(#[source] eukhe_durable::session::SessionError),
}

#[derive(Debug, thiserror::Error)]
enum AwaitedBashError {
  #[error(transparent)]
  Spawn(#[from] BashSpawnError),
  #[error("the bash run failed: {0}")]
  Join(#[source] tokio::task::JoinError),
  #[error("{0:#}")]
  Record(anyhow::Error),
}

type BashEnd = Result<BashResult, BashSpawnError>;

struct RunBash<'a> {
  command: &'a str,
  cwd: &'a str,
  prefix: Option<&'a str>,
  shell_path: Option<&'a str>,
  user_bash: &'a UserBash,
  job: Job,
  cancel: CancellationToken,
  stream: Arc<OutputStream>,
}

type ChunkTarget = (
  Arc<std::sync::Mutex<crate::worker::SessionCore>>,
  Arc<crate::worker::EventPump>,
);

struct OutputStream {
  output: BoundedOutput,
  on_chunk: Option<ChunkTarget>,
  job: Job,
}

impl OutputStream {
  fn shared(storage_dir: Option<&Path>, on_chunk: Option<ChunkTarget>, job: Job) -> Arc<Self> {
    Arc::new(Self {
      output: BoundedOutput::in_session(storage_dir, job.id().as_str(), Truncation::default()),
      on_chunk,
      job,
    })
  }

  async fn push(&self, data: &[u8]) {
    let text = sanitize_output(&String::from_utf8_lossy(data));
    if text.is_empty() {
      return;
    }
    self.output.push(&text).await;
    self.job.record(JobEvent::Output(text.len() as u64));
    if let Some((core, events)) = &self.on_chunk {
      emit_worker_event_with(core, events, SessionEvent::BashOutput { chunk: text });
    }
  }
}

fn kill_process_group(group: Option<i32>) {
  if let Some(group) = group {
    let _ = eukhe_core::platform::process::kill_process_group_or_pid(group);
  }
}

async fn pump(reader: Option<impl AsyncRead + Unpin>, stream: &OutputStream) {
  let Some(mut reader) = reader else {
    return;
  };
  let mut buffer = [0u8; 8192];
  loop {
    match reader.read(&mut buffer).await {
      Ok(0) | Err(_) => break,
      Ok(read) => stream.push(&buffer[..read]).await,
    }
  }
}

async fn run_bash(run: RunBash<'_>) -> BashEnd {
  let RunBash {
    command,
    cwd,
    prefix,
    shell_path,
    user_bash,
    job,
    cancel,
    stream,
  } = run;
  let end: BashEnd = async {
    let prefixed;
    let resolved = match prefix.filter(|prefix| !prefix.is_empty()) {
      Some(prefix) => {
        prefixed = format!("{prefix}\n{command}");
        prefixed.as_str()
      }
      None => command,
    };
    if !Path::new(cwd).exists() {
      return Err(BashSpawnError::MissingCwd {
        cwd: cwd.to_owned(),
      });
    }
    let shell = eukhe_core::platform::shell::get_shell_config(shell_path)
      .map_err(|source| BashSpawnError::Shell { source })?;
    let mut process = tokio::process::Command::new(&shell.shell);
    process
      .args(&shell.args)
      .arg(resolved)
      .current_dir(cwd)
      .stdin(Stdio::null())
      .stdout(Stdio::piped())
      .stderr(Stdio::piped());
    eukhe_core::platform::process::set_new_process_group(process.as_std_mut());
    let mut child = process.spawn()?;
    let group = child.id().and_then(|pid| i32::try_from(pid).ok());
    let _running = child
      .id()
      .map(eukhe_types::platform::group_journal::RunningGroup::record);
    if user_bash.abort_requested.load(Ordering::SeqCst) {
      cancel.cancel();
    }
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    let pumps = futures::future::join(pump(stdout, &stream), pump(stderr, &stream));
    tokio::pin!(pumps);
    tokio::select! {
        ((), ()) = &mut pumps => {}
        () = cancel.cancelled() => {
            kill_process_group(group);
            pumps.await;
        }
    }
    let waited = tokio::select! {
        biased;
        waited = child.wait() => waited,
        () = cancel.cancelled() => {
            kill_process_group(group);
            child.wait().await
        }
    };
    let exit_code = waited.ok().and_then(|status| status.code()).map(i64::from);
    let cancelled = user_bash.abort_requested.load(Ordering::SeqCst) || cancel.is_cancelled();
    let (output, bounded) = stream.output.projection().await;
    let (omitted, artifact) = match bounded {
      Some(diagnostic) => {
        if diagnostic.artifact.is_none() {
          eprintln!("eukhe-daemon: user bash: {}", diagnostic.message);
        }
        (diagnostic.omitted, diagnostic.artifact)
      }
      None => (None, None),
    };
    Ok(BashResult {
      output,
      exit_code: if cancelled { None } else { exit_code },
      cancelled,
      omitted,
      artifact,
      detached: None,
    })
  }
  .await;
  job.record(match &end {
    Err(_) => JobEvent::Exited(127),
    Ok(result) => match result.exit_code {
      Some(code) => JobEvent::Exited(code),
      None => JobEvent::Killed,
    },
  });
  lock(&user_bash.runs).retain(|run| run.id() != job.id());
  end
}

struct BashRow<'a> {
  command: &'a str,
  result: &'a BashResult,
  exclude_from_context: bool,
  request_id: String,
}

async fn record_bash_result(hosted: &HostedSession, row: BashRow<'_>) -> anyhow::Result<()> {
  let data = BashEntryData {
    command: row.command.to_string(),
    output: row.result.output.clone(),
    exit_code: row.result.exit_code,
    cancelled: row.result.cancelled,
    omitted: row.result.omitted,
    artifact: row.result.artifact.clone(),
    exclude_from_context: row.exclude_from_context.then_some(true),
  };
  let entry = bash_entry_draft(data, crate::util::now_ms())?;
  hosted
    .main()?
    .submit(
      WriteSubmissionDraft {
        request_id: Some(row.request_id),
        entry,
      },
      &BACKGROUND_CONTEXT,
    )
    .await?;
  hosted.events_delivered().await;
  Ok(())
}

async fn settle_awaited_run(
  hosted: &HostedSession,
  roster_pushes: &crate::roster_activity::RosterPushQueue,
  command: &str,
  request_id: String,
  joined: Result<BashEnd, tokio::task::JoinError>,
) -> Result<BashResult, AwaitedBashError> {
  let end = joined.map_err(AwaitedBashError::Join)?;
  roster_pushes.push();
  let result = end?;
  let row = BashRow {
    command,
    result: &result,
    exclude_from_context: false,
    request_id,
  };
  record_bash_result(hosted, row)
    .await
    .map_err(AwaitedBashError::Record)?;
  Ok(result)
}

fn sanitize_output(text: &str) -> String {
  let stripped = strip_ansi(text);
  let mut out = String::with_capacity(stripped.len());
  for character in stripped.chars() {
    let code = character as u32;
    if matches!(code, 0x09 | 0x0a | 0x0d) {
      out.push(character);
      continue;
    }
    if code <= 0x1f || (0xfff9..=0xfffb).contains(&code) {
      continue;
    }
    out.push(character);
  }
  out.replace('\r', "")
}

fn strip_ansi(text: &str) -> String {
  let mut out = String::with_capacity(text.len());
  let mut chars = text.chars();
  while let Some(character) = chars.next() {
    if character != '\u{1b}' {
      out.push(character);
      continue;
    }
    match chars.next() {
      Some('[') => {
        for next in chars.by_ref() {
          if ('\u{40}'..='\u{7e}').contains(&next) {
            break;
          }
        }
      }
      Some(_) => {}
      None => break,
    }
  }
  out
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::durable_test_support::{created_worker, worker_rows};
  use eukhe_core::durable::jobs::JobEnd;
  use serde_json::json;
  use std::time::{Duration, Instant};

  const SESSION: &str = "bash-session";

  async fn bash_rows(worker: &Worker) -> Vec<Value> {
    worker_rows(worker, "eukhe.bash").await
  }

  async fn bash_running(worker: &Worker) -> bool {
    let state = worker
      .dispatch(
        "get_connection_state",
        &json!({ "activeSessionId": SESSION }),
      )
      .await;
    state.data.expect("state data")["isBashRunning"] == json!(true)
  }

  async fn wait_bash_running(worker: &Worker, running: bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while bash_running(worker).await != running {
      assert!(
        Instant::now() < deadline,
        "isBashRunning never became {running}"
      );
      tokio::time::sleep(Duration::from_millis(10)).await;
    }
  }

  #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
  async fn execute_bash_and_wait_matches_the_ts_result_shape() {
    let (_dir, worker) = created_worker(SESSION, json!(["ack"])).await;
    let response = worker
      .dispatch(
        "execute_bash_and_wait",
        &json!({ "activeSessionId": SESSION, "command": "echo hello" }),
      )
      .await;
    assert!(response.success, "failed: {response:?}");
    let data = response.data.expect("data");
    assert_eq!(
      data,
      json!({ "output": "hello\n", "exitCode": 0, "cancelled": false })
    );

    let rows = bash_rows(&worker).await;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["role"], json!("bashExecution"));
    assert_eq!(rows[0]["command"], json!("echo hello"));
    assert_eq!(rows[0]["output"], json!("hello\n"));
    assert_eq!(rows[0]["exitCode"], json!(0));
    assert!(rows[0].get("excludeFromContext").is_none());

    let response = worker
      .dispatch(
        "execute_bash_and_wait",
        &json!({ "activeSessionId": SESSION, "command": "echo boom >&2; exit 3" }),
      )
      .await;
    assert!(response.success);
    let data = response.data.expect("data");
    assert_eq!(data["exitCode"], json!(3));
    assert_eq!(data["output"], json!("boom\n"));

    let response = worker
      .dispatch(
        "execute_bash_and_wait",
        &json!({ "activeSessionId": SESSION }),
      )
      .await;
    assert!(!response.success);
    assert_eq!(
      response.error.as_deref(),
      Some("execute_bash_and_wait requires a command")
    );
  }

  #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
  async fn a_long_run_keeps_its_end_and_names_the_artifact() {
    let (_dir, worker) = created_worker(SESSION, json!(["ack"])).await;
    let response = worker
      .dispatch(
        "execute_bash_and_wait",
        &json!({ "activeSessionId": SESSION, "command": "seq 1 5000" }),
      )
      .await;
    assert!(response.success, "failed: {response:?}");
    let data = response.data.expect("data");
    let lines = |range: std::ops::RangeInclusive<u32>| {
      range.map(|n| n.to_string() + "\n").collect::<String>()
    };
    let (all, head, tail) = (lines(1..=5000), lines(1..=1000), lines(4001..=5000));
    assert_eq!(data["output"], json!(format!("{head}{tail}")));
    assert_eq!(
      data["omitted"],
      json!({
          "bytes": all.len() - head.len() - tail.len(),
          "lines": 3000,
          "at": { "afterLine": 1000 },
      })
    );
    let artifact = Path::new(data["artifact"].as_str().expect("artifact path"));
    let hosted = worker.session.get().expect("hosted session");
    let storage_dir = hosted.storage_dir().expect("storage dir");
    assert!(
      artifact.starts_with(storage_dir.join("tool-output")),
      "{artifact:?} is in the session"
    );
    assert_eq!(std::fs::read_to_string(artifact).expect("artifact"), all);
  }

  #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
  async fn a_retried_run_id_records_one_row() {
    let (_dir, worker) = created_worker(SESSION, json!(["ack"])).await;
    for _ in 0..2 {
      let response = worker
        .dispatch(
          "execute_bash_and_wait",
          &json!({ "activeSessionId": SESSION, "command": "echo once", "runId": "run-1" }),
        )
        .await;
      assert!(response.success, "failed: {response:?}");
    }
    assert_eq!(bash_rows(&worker).await.len(), 1);
  }

  #[test]
  fn an_abandoned_awaited_run_releases_the_flag() {
    let user_bash = UserBash::new();
    assert!(!user_bash.is_running());
    {
      let _awaited = user_bash.begin_awaited();
      assert!(user_bash.is_running());
    }
    assert!(
      !user_bash.is_running(),
      "the dropped bracket left the awaited count stuck on"
    );
  }

  #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
  async fn an_awaited_bash_run_reports_running_to_the_connection_state() {
    let (dir, worker) = created_worker(SESSION, json!(["ack"])).await;
    let gate = dir.path().join("gate");
    let command = format!("while [ ! -f {} ]; do sleep 0.01; done", gate.display());
    let runner = Arc::clone(&worker);
    let run = tokio::spawn(async move {
      runner
        .dispatch(
          "execute_bash_and_wait",
          &json!({ "activeSessionId": SESSION, "command": command }),
        )
        .await
    });
    wait_bash_running(&worker, true).await;
    std::fs::write(&gate, "").expect("open the gate");
    let response = run.await.expect("the awaited run task panicked");
    assert!(response.success, "failed: {response:?}");
    assert!(
      !bash_running(&worker).await,
      "the settled run left the flag on"
    );
  }

  #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
  async fn an_awaited_run_past_the_budget_answers_detached_and_its_end_records_its_row() {
    let (dir, worker) = created_worker(SESSION, json!(["ack"])).await;
    std::fs::write(
      dir.path().join("agent").join("settings.json"),
      r#"{"toolBlockingBudgetMs":300}"#,
    )
    .expect("settings");
    let gate = dir.path().join("gate");
    let command = format!(
      "echo started; while [ ! -f {} ]; do sleep 0.01; done; echo done",
      gate.display()
    );
    let response = worker
      .dispatch(
        "execute_bash_and_wait",
        &json!({ "activeSessionId": SESSION, "command": command }),
      )
      .await;
    assert!(response.success, "failed: {response:?}");
    let data = response.data.expect("data");
    let job = data["detached"]["job"].clone();
    assert_eq!(
      data,
      json!({
          "output": "started\n",
          "cancelled": false,
          "detached": { "job": job, "budgetMs": 300 },
      })
    );
    let hosted = worker.session.get().expect("hosted session");
    let running = hosted
      .deps()
      .jobs
      .get(job.as_str().expect("job id"))
      .expect("the run's job");
    assert!(running.is_running() && bash_running(&worker).await);
    assert_eq!(bash_rows(&worker).await.len(), 0);

    std::fs::write(&gate, "").expect("open the gate");
    assert_eq!(
      tokio::time::timeout(Duration::from_secs(10), running.ended())
        .await
        .expect("the run ends"),
      JobEnd::Exited(0)
    );
    let deadline = Instant::now() + Duration::from_secs(10);
    let rows = loop {
      let rows = bash_rows(&worker).await;
      if !rows.is_empty() {
        break rows;
      }
      assert!(Instant::now() < deadline, "the detached run never recorded");
      tokio::time::sleep(Duration::from_millis(10)).await;
    };
    assert_eq!(
      (
        rows.len(),
        rows[0]["output"].clone(),
        rows[0]["exitCode"].clone()
      ),
      (1, json!("started\ndone\n"), json!(0))
    );
    wait_bash_running(&worker, false).await;
  }

  #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
  async fn execute_bash_claims_the_slot_and_aborts() {
    let (_dir, worker) = created_worker(SESSION, json!(["ack"])).await;
    let response = worker
      .dispatch(
        "execute_bash",
        &json!({
            "activeSessionId": SESSION,
            "command": "sleep 30",
            "excludeFromContext": true,
        }),
      )
      .await;
    assert!(response.success, "failed: {response:?}");
    assert!(response.data.is_none(), "responds before completion");

    assert!(bash_running(&worker).await);
    let refusal = worker
      .dispatch(
        "execute_bash",
        &json!({ "activeSessionId": SESSION, "command": "echo nope" }),
      )
      .await;
    assert!(!refusal.success);
    assert_eq!(
      refusal.error.as_deref(),
      Some("A bash command is already running")
    );

    let aborted = worker
      .dispatch("abort_bash", &json!({ "activeSessionId": SESSION }))
      .await;
    assert!(aborted.success, "failed: {aborted:?}");
    wait_bash_running(&worker, false).await;
    let rows = bash_rows(&worker).await;
    assert_eq!(rows.len(), 1, "the cancelled run still records");
    assert_eq!(rows[0]["cancelled"], json!(true));
    assert_eq!(rows[0]["excludeFromContext"], json!(true));
    assert!(
      rows[0].get("exitCode").is_none(),
      "killed runs carry no exit code"
    );
  }

  #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
  async fn abort_bash_kills_a_command_that_closed_its_pipes() {
    let (dir, worker) = created_worker(SESSION, json!(["ack"])).await;
    let closed = dir.path().join("closed");
    let command = format!(
      "touch {}; exec >/dev/null 2>&1; sleep 1e6",
      closed.display()
    );
    let response = worker
      .dispatch(
        "execute_bash",
        &json!({ "activeSessionId": SESSION, "command": command }),
      )
      .await;
    assert!(response.success, "failed: {response:?}");
    let deadline = Instant::now() + Duration::from_secs(10);
    while !closed.exists() {
      assert!(Instant::now() < deadline, "the command never ran");
      tokio::time::sleep(Duration::from_millis(10)).await;
    }
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(bash_running(&worker).await);

    let aborted = worker
      .dispatch("abort_bash", &json!({ "activeSessionId": SESSION }))
      .await;
    assert!(aborted.success, "failed: {aborted:?}");
    wait_bash_running(&worker, false).await;
    let rows = bash_rows(&worker).await;
    assert_eq!((rows.len(), rows[0]["cancelled"].clone()), (1, json!(true)));
  }

  #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
  async fn transient_execute_bash_records_nothing() {
    let (_dir, worker) = created_worker(SESSION, json!(["ack"])).await;
    let response = worker
      .dispatch(
        "execute_bash",
        &json!({
            "activeSessionId": SESSION,
            "command": "echo transient",
            "transient": true,
        }),
      )
      .await;
    assert!(response.success, "failed: {response:?}");
    wait_bash_running(&worker, false).await;
    assert_eq!(
      bash_rows(&worker).await.len(),
      0,
      "transient runs record nothing"
    );
  }

  #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
  async fn execute_bash_and_wait_refuses_a_missing_cwd() {
    let (_dir, worker) = created_worker(SESSION, json!(["ack"])).await;
    lock(&worker.core).cwd = "/nonexistent-bash-cwd".to_string();
    let response = worker
      .dispatch(
        "execute_bash_and_wait",
        &json!({ "activeSessionId": SESSION, "command": "pwd" }),
      )
      .await;
    assert!(!response.success);
    assert_eq!(
      response.error.as_deref(),
      Some(
        "Working directory does not exist: /nonexistent-bash-cwd\nCannot execute bash commands."
      )
    );
  }

  #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
  async fn kernel_bash_activity_answers_not_running_before_a_kernel_boots() {
    let (_dir, worker) = created_worker(SESSION, json!(["ack"])).await;
    let listed = worker
      .dispatch("list_kernel_bash", &json!({ "activeSessionId": SESSION }))
      .await;
    assert!(!listed.success);
    assert_eq!(listed.error.as_deref(), Some("Kernel is not running"));
    let missing = worker
      .dispatch("tail_kernel_bash", &json!({ "activeSessionId": SESSION }))
      .await;
    assert_eq!(missing.error.as_deref(), Some("activityId is required"));
    let lines = worker
      .dispatch(
        "tail_kernel_bash",
        &json!({ "activeSessionId": SESSION, "activityId": "a", "lines": 0 }),
      )
      .await;
    assert_eq!(
      lines.error.as_deref(),
      Some("lines must be between 1 and 200")
    );
  }

  #[test]
  fn sanitize_output_matches_the_ts_chain() {
    assert_eq!(sanitize_output("clean\r\noutput"), "clean\noutput");
    assert_eq!(
      sanitize_output("\u{1b}[32mgreen\u{1b}[0m plain"),
      "green plain"
    );
    assert_eq!(
      sanitize_output("keep\ttab\nand\x00drop"),
      "keep\ttab\nanddrop"
    );
    assert_eq!(sanitize_output("format\u{fff9}gone"), "formatgone");
  }
}
