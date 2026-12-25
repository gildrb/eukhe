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

/// The user-bash slot: one command runs at a time (TS `_userBashRunning`
/// plus the per-invocation abort controllers), with a kill switch the
/// `abort_bash` command pulls.
pub(crate) struct UserBash {
  /// The user-bash claim (`execute_bash` only; TS `runUserBash` guard).
  running: AtomicBool,
  /// Awaited bash runs in flight (TS `_bashAbortControllers.size`:
  /// `execute_bash_and_wait` runs count toward `isBashRunning` without
  /// claiming the exclusive user slot).
  awaited: AtomicUsize,
  /// An abort was requested: the settled result reports cancelled.
  abort_requested: AtomicBool,
  /// The jobs of the runs in flight (user bash and awaited runs):
  /// `abort_bash` kills them.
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

  /// Claim the slot; `false` when a user command is already running.
  /// A fresh claim clears any stale abort request (TS clears
  /// `_userBashAbortRequested` at each start, so a leftover flag cannot
  /// cancel an unrelated later run).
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

  /// Whether a user bash or an awaited bash run is in flight (TS
  /// `isBashRunning`: `_bashAbortControllers.size > 0 ||
  /// _userBashRunning`).
  pub(crate) fn is_running(&self) -> bool {
    self.running.load(Ordering::SeqCst) || self.awaited.load(Ordering::SeqCst) > 0
  }

  /// Count one awaited run (`execute_bash_and_wait`) toward
  /// [`Self::is_running`]; the awaited path owns no exclusive slot. The
  /// returned bracket decrements on drop, so a run future dropped
  /// mid-await (a task teardown) cannot leave the count stuck on.
  pub(crate) fn begin_awaited(&self) -> AwaitedRun<'_> {
    self.awaited.fetch_add(1, Ordering::SeqCst);
    AwaitedRun { user_bash: self }
  }

  /// Record, then start, the job of one run of `command` on the session's
  /// `jobs`: its start is durable before the run launches anything. Its
  /// kill cancels the returned token, on which the run kills its process
  /// group.
  ///
  /// # Errors
  ///
  /// The start record did not commit: nothing runs.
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

  /// Kill every run in flight (TS `abortBash` aborts every controller);
  /// the settled runs report cancelled.
  pub(crate) fn abort(&self) {
    self.abort_requested.store(true, Ordering::SeqCst);
    for job in lock(&self.runs).iter() {
      job.kill();
    }
  }
}

impl Worker {
  /// Rust-native kernel bash activity commands. These inspect the Python
  /// handle registry of the main conversation's kernel (never booting
  /// one), not the user-bash slot or a client-supplied PID.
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
      if let Some(value) = payload.get("lines") {
        value
          .as_u64()
          .and_then(|lines| usize::try_from(lines).ok())
          .filter(|lines| (1..=200).contains(lines))
          .context("lines must be between 1 and 200")?
      } else {
        50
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
      object.remove("id"); // kernel request id, not activity id
      object.remove("activityId");
      if let Some(activity_id) = activity_id {
        object.insert("id".to_string(), json!(activity_id));
      }
    }
    Ok(Some(fields))
  }

  /// `execute_bash { command, excludeFromContext?, transient?, runId? }`
  /// (TS `runUserBash`): the already-running guard rejects a second
  /// command, the response goes out before the run completes, output
  /// streams as `bash_output` events, and the settled `bash_end` (plus
  /// the durable `eukhe.bash` row, unless transient) follows. The row is a
  /// write submission keyed by the run's request id, so a retried write
  /// never records the run twice; the Harness inbox places it at the next
  /// boundary while a run is busy. The job's start is durable before the
  /// response, so a rewind that follows it sees the job.
  pub(crate) async fn handle_execute_bash(&self, payload: &Value) -> CommandResult {
    let hosted = self.ready_session()?;
    let command = payload
      .get("command")
      .and_then(Value::as_str)
      .context("execute_bash requires a command")?;
    let admission = crate::worker::RunAdmission::try_enter(&self.core)?;
    // Claim the slot synchronously (TS claims before the async dispatch
    // could slip a second command through).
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
    // The run outlives the response (bash can exceed the client's
    // request timeout); completion streams via bash_end.
    let core = Arc::clone(&self.core);
    let events = Arc::clone(&self.events);
    let session = self.session.clone();
    let user_bash = Arc::clone(&self.user_bash);
    let command = command.to_string();
    let agent_dir = self.config.agent_dir.clone();
    // The job's start is durable before the command launches.
    let started = user_bash.start_run(&hosted.deps().jobs, &command).await;
    tokio::spawn(async move {
      let outcome = match started {
        Ok((job, cancel)) => {
          let stream = OutputStream::shared(
            hosted.storage_dir(),
            Some((Arc::clone(&core), Arc::clone(&events))),
            job.clone(),
          );
          // The run holds its job, not the session.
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
      // Even a failed launch publishes an empty end and, unless transient, a row.
      let (result, error) = (outcome).map_or_else(
        |error| (BashResult::default(), Some(error)),
        |result| (result, None),
      );
      // Persist the durable row (transient runs live only in their
      // pane; reloads and rebuilds cannot resurface them).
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

  /// `execute_bash_and_wait { command }` (TS `executeBash` over the
  /// awaited path): run, record the row, and answer the `BashResult` wire
  /// shape. The call blocks at most the session's blocking budget: past
  /// it the answer is detached (`detached: {job, budgetMs}`, the output
  /// so far), and the run's end records its row in the background.
  pub(crate) async fn handle_execute_bash_and_wait(&self, payload: &Value) -> CommandResult {
    let hosted = self.ready_session()?;
    let command = payload
      .get("command")
      .and_then(Value::as_str)
      .context("execute_bash_and_wait requires a command")?;
    // A user bash is work a stop interrupts: it holds the run gate
    // until it settles or detaches (a detached run counts as running).
    let _admission = crate::worker::RunAdmission::enter(&self.core).await;
    // A fresh run owns a fresh abort state (each TS invocation owns its
    // own controller).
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
    // The job's start is durable before the command launches.
    let (job, cancel) = self
      .user_bash
      .start_run(&hosted.deps().jobs, command)
      .await?;
    // The awaited path emits nothing (TS passes no `onChunk`).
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

  /// `abort_bash` (TS `abortBash`): kill the in-flight command; the
  /// settled run reports cancelled. Always a success.
  pub(crate) fn handle_abort_bash(&self) -> CommandResult {
    self.ready_session()?;
    self.user_bash.abort();
    Ok(None)
  }
}

/// The write-submission request id of one bash run: the client's `runId`
/// when it names the run, else a fresh id minted when the run starts (one
/// run, one row).
fn bash_request_id(run_id: Option<&str>) -> String {
  if let Some(run_id) = run_id.filter(|run_id| !run_id.is_empty()) {
    format!("user-bash:{run_id}")
  } else {
    format!("user-bash:{}", uuid::Uuid::new_v4())
  }
}

fn lock<T>(mutex: &std::sync::Mutex<T>) -> std::sync::MutexGuard<'_, T> {
  mutex
    .lock()
    .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// The wire identity echoed on `bash_start`/`bash_end` (TS `identity`).
/// The drop-bracket [`UserBash::begin_awaited`] returns: one awaited run's
/// contribution to the `isBashRunning` flag, released even when the run's
/// future is dropped mid-await.
pub(crate) struct AwaitedRun<'a> {
  user_bash: &'a UserBash,
}

impl Drop for AwaitedRun<'_> {
  fn drop(&mut self) {
    self.user_bash.awaited.fetch_sub(1, Ordering::SeqCst);
  }
}

/// The `BashResult` wire shape.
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
  /// Set when the awaited call outlived the blocking budget: the run
  /// goes on as this job.
  #[serde(skip_serializing_if = "Option::is_none")]
  detached: Option<DetachedRun>,
}

/// An awaited run that outlived the blocking budget.
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct DetachedRun {
  job: JobId,
  budget_ms: u64,
}

/// Why a user bash could not run its command.
#[derive(Debug, thiserror::Error)]
enum BashSpawnError {
  /// TS local operations reject before spawning.
  #[error("Working directory does not exist: {cwd}\nCannot execute bash commands.")]
  MissingCwd { cwd: String },
  /// The configured shell does not resolve.
  #[error("{source}")]
  Shell {
    #[source]
    source: anyhow::Error,
  },
  #[error(transparent)]
  Spawn(#[from] std::io::Error),
  /// The job's start record did not commit, so nothing was launched.
  #[error("the bash job's start could not be recorded: {0}")]
  Record(#[source] eukhe_durable::session::SessionError),
}

/// Why an awaited user bash answers no result.
#[derive(Debug, thiserror::Error)]
enum AwaitedBashError {
  #[error(transparent)]
  Spawn(#[from] BashSpawnError),
  /// The run's task panicked or was cancelled.
  #[error("the bash run failed: {0}")]
  Join(#[source] tokio::task::JoinError),
  /// The durable row did not record.
  #[error("{0:#}")]
  Record(anyhow::Error),
}

type BashEnd = Result<BashResult, BashSpawnError>;

/// One process run (TS `executeBashWithOperations` over the local bash
/// operations), its output bounded once.
struct RunBash<'a> {
  command: &'a str,
  cwd: &'a str,
  prefix: Option<&'a str>,
  shell_path: Option<&'a str>,
  user_bash: &'a UserBash,
  /// The run's job ([`UserBash::start_run`]), which the run ends.
  job: Job,
  /// Cancelled by the job's kill.
  cancel: CancellationToken,
  stream: Arc<OutputStream>,
}

/// The streaming emit target of a run's chunks (the executor's `onChunk`).
type ChunkTarget = (
  Arc<std::sync::Mutex<crate::worker::SessionCore>>,
  Arc<crate::worker::EventPump>,
);

/// The streaming accumulator (TS `onData`): the sanitizing decode, the one
/// bound with its artifact, the chunk callback, and the job's output.
struct OutputStream {
  output: BoundedOutput,
  /// `None` on the awaited path, which emits nothing.
  on_chunk: Option<ChunkTarget>,
  job: Job,
}

impl OutputStream {
  /// The accumulator of `job`'s run; an output past the bound keeps its
  /// artifact in `storage_dir` (the session's storage).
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

/// Kill a run's process group when it has one; a group already gone has
/// nothing left to kill.
fn kill_process_group(group: Option<i32>) {
  if let Some(group) = group {
    let _ = eukhe_core::platform::process::kill_process_group_or_pid(group);
  }
}

/// Each piped stream contributes chunks in read order to the same accumulator.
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

/// Run one command to its end, then end its job: a run that could not
/// spawn exits 127 (the shell's code for a command it cannot run), a
/// cancelled run or a signal death is killed, else it exits with its
/// code.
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
      // TS local operations reject before spawning.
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
    // Its own process group, so a kill reaches every process it starts.
    eukhe_core::platform::process::set_new_process_group(process.as_std_mut());
    let mut child = process.spawn()?;
    let group = child.id().and_then(|pid| i32::try_from(pid).ok());
    // The group is on the worker's journal while it runs, so the
    // supervisor kills it when this worker dies without its teardown.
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
  job.record(if let Ok(result) = &end {
    if let Some(code) = result.exit_code {
      JobEvent::Exited(code)
    } else {
      JobEvent::Killed
    }
  } else {
    JobEvent::Exited(127)
  });
  lock(&user_bash.runs).retain(|run| run.id() != job.id());
  end
}

/// One settled run's durable row.
struct BashRow<'a> {
  command: &'a str,
  result: &'a BashResult,
  exclude_from_context: bool,
  request_id: String,
}

/// Record one bash outcome as the durable `eukhe.bash` row (TS
/// `recordBashResult`; the row renders as a `bashExecution` message and
/// joins the model context unless excluded) through a write submission on
/// the main conversation, then wait until its `message_start`/`message_end`
/// pair reached the wire (so `bash_end` follows the row, as before).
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

/// Settle one awaited run (`execute_bash_and_wait`): flush the roster, then
/// record its row. The awaited path emits no session events, so the live
/// roster feed has no trigger of its own — TS's `execute_bash_and_wait`
/// flushes in the command's `finally`; the port enqueues the same flush
/// (the summary composes fresh, so the settled run reads idle on the
/// roster). The result, or the error the call answers.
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

/// Sanitize one output chunk (TS `strip-ansi` + `sanitizeBinaryOutput` +
/// the `\r` strip in the executor's `onData`).
fn sanitize_output(text: &str) -> String {
  let stripped = strip_ansi(text);
  let mut out = String::with_capacity(stripped.len());
  for character in stripped.chars() {
    let code = character as u32;
    // Tab, newline, carriage return stay.
    if matches!(code, 0x09 | 0x0a | 0x0d) {
      out.push(character);
      continue;
    }
    // Control characters and the format characters that break width
    // rendering drop (TS `sanitizeBinaryOutput`).
    if code <= 0x1f || (0xfff9..=0xfffb).contains(&code) {
      continue;
    }
    out.push(character);
  }
  out.replace('\r', "")
}

/// Strip ANSI escape sequences (CSI sequences and the simple two-byte
/// escapes the `strip-ansi` package handles).
fn strip_ansi(text: &str) -> String {
  let mut out = String::with_capacity(text.len());
  let mut chars = text.chars();
  while let Some(character) = chars.next() {
    if character != '\u{1b}' {
      out.push(character);
      continue;
    }
    match chars.next() {
      // CSI: parameters and intermediates run to the final byte
      // (0x40-0x7e).
      Some('[') => {
        for next in chars.by_ref() {
          if ('\u{40}'..='\u{7e}').contains(&next) {
            break;
          }
        }
      }
      // A simple escape sequence: one following byte.
      Some(_) => {}
      // A trailing escape with nothing after it drops.
      None => break,
    }
  }
  out
}

#[cfg(test)]
#[path = "user_bash_tests.rs"]
mod tests;
