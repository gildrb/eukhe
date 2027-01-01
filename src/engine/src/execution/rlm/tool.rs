use std::fmt::Write as _;
use std::future::Future;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::Duration;

use eukhe_ai::typebox::{TSchema, Type};
use eukhe_chord::context::Context;
use eukhe_chord::json::JsonValue;
use eukhe_durable::harness::define::define_tool;
use eukhe_durable::harness::types::{
  OmittedAt, OmittedOutput, OutputRetain, ToolDiagnostic, ToolDiagnosticSeverity, ToolExecutionApi,
  ToolExecutionApiExt, ToolExecutionMode, ToolExecutionResult, ToolOutputChunk, ToolRegistration,
  ToolReplay,
};
use eukhe_durable::harness::{OutputLimits, Truncation};
use eukhe_durable::session::{SessionError, SessionResult};
use eukhe_types::job::JobId;
use eukhe_types::output::describe_bound;
use eukhe_types::pi_ai::{ImageContent, JsonValue as PiJsonValue, TextContent, UserContentBlock};
use eukhe_types::shell::{ShellEffect, ShellEffects};
use futures::FutureExt;
use serde_json::json;

use super::kernels::ConversationKernel;
use super::wait;
use super::RlmRuntime;
use crate::execution::bounded_output::BoundedOutput;
use crate::execution::kernel::cancellation::AbortSignal as KernelAbortSignal;
use crate::execution::kernel::shared::{
  CellJob, ExecuteOptions, ExecuteResult, ExecuteStatus, KernelAttachment, KernelSentAgentMessage,
  LateSentAgentMessageCallback, OutputSink, StreamCallback, StreamName, KERNEL_ABORT_GRACE_MS,
};
use crate::execution::kernel::state_snapshot::snapshot_path_in;
use crate::execution::kernel::KernelBootstrapProgressHandler;
use crate::execution::kernel::ReplKernelManager;
use crate::execution::runner::{Gate, Runner};
use crate::orchestration::jobs::{self, Job, JobEvent, JobKind, JobSpec, Wait};

pub const PYTHON_TOOL_NAME: &str = "python";

const PYTHON_TOOL_DESCRIPTION: &str = "Run Python in a persistent REPL (not IPython): top-level `await` works; the last expression is shown. `%pip install <pkg>` installs its locked version; no `!cmd`: shell is `bash('cmd')`/`await bash('cmd')`. State persists across calls and is revived best-effort on resume. A cell runs at once. Prefer `read` for files (`edit` needs its header) and the `bash` tool for read-only commands. The REPL has its own venv: run the project's imports, tests and CLIs through `bash()`. A cell past the blocking budget continues as a job holding the kernel; its end arrives as `[job-settled ...]`.";

const IMAGE_MIME_TYPES: [&str; 4] = ["image/jpeg", "image/png", "image/gif", "image/webp"];

const PYTHON_VERSION: &str = "python@1";

#[must_use]
pub fn python_parameters() -> TSchema {
  crate::execution::tool_contract::parameters(1, [("code", Type::string())])
}

pub(crate) fn python_tool(runtime: &Arc<RlmRuntime>) -> Arc<ToolRegistration> {
  let runtime = Arc::clone(runtime);
  let runner = Runner {
    caps: ShellEffects::of(&[ShellEffect::Exec]),
    gate: Gate::EachCall,
  };
  let mut registration = ToolRegistration::new(
    PYTHON_TOOL_NAME,
    PYTHON_TOOL_DESCRIPTION,
    python_parameters(),
    move |args: PiJsonValue, api: Arc<dyn ToolExecutionApi>, cx: Context| {
      let runtime = Arc::clone(&runtime);
      async move { execute(&runtime, &args, api, &cx).await }
    },
  );
  registration.execution_mode = Some(ToolExecutionMode::Sequential);
  registration.truncation = Truncation::On(OutputLimits {
    retain: OutputRetain::Tail,
    ..OutputLimits::default()
  });
  registration.replay = Some(ToolReplay::Unsafe);
  registration.extra = Some(Arc::new(runner));
  define_tool(registration)
}

fn session_error(error: &anyhow::Error) -> SessionError {
  SessionError::error(format!("{error:#}"))
}

pub(crate) fn aborted(cx: &Context) -> Option<SessionError> {
  cx.abort_signal()
    .and_then(|signal| signal.reason())
    .map(SessionError::Aborted)
}

fn error_result(message: String) -> ToolExecutionResult {
  ToolExecutionResult {
    output: Some(vec![UserContentBlock::Text(TextContent::new(message))]),
    is_error: Some(true),
    ..ToolExecutionResult::default()
  }
}

fn kernel_failure(cx: &Context, error: &anyhow::Error) -> SessionResult<ToolExecutionResult> {
  if let Some(abort) = aborted(cx) {
    Err(abort)
  } else {
    Ok(error_result(format!("{error:#}")))
  }
}

pub(crate) async fn call_aborted(cx: &Context) {
  if let Some(signal) = cx.abort_signal() {
    signal.cancelled().await;
  } else {
    std::future::pending::<()>().await;
  }
}

fn cell_label(args: &PiJsonValue, code: &str) -> String {
  args
    .get("i")
    .and_then(PiJsonValue::as_str)
    .map(str::trim)
    .filter(|intent| !intent.is_empty())
    .or_else(|| code.lines().map(str::trim).find(|line| !line.is_empty()))
    .unwrap_or(PYTHON_TOOL_NAME)
    .to_owned()
}

#[tracing::instrument(skip_all, fields(call = api.call_id()))]
async fn execute(
  runtime: &RlmRuntime,
  args: &PiJsonValue,
  api: Arc<dyn ToolExecutionApi>,
  cx: &Context,
) -> SessionResult<ToolExecutionResult> {
  let Some(code) = args.get("code").and_then(PiJsonValue::as_str) else {
    return Err(SessionError::error("python tool requires a code string"));
  };
  let code = code.to_owned();
  let label = cell_label(args, &code);
  let budget = runtime.deps.blocking_budget();
  let mut deadline = tokio::time::Instant::now() + budget;
  let conversation_id = api.conversation_id();
  let cwd = api
    .agent(cx)
    .await?
    .cwd
    .clone()
    .map_or_else(|| runtime.deps.cwd.clone(), PathBuf::from);
  let kernel = runtime
    .kernels
    .kernel(conversation_id, cwd)
    .map_err(|error| session_error(&error))?;

  if let Some(running) = kernel.jobs.running() {
    return if let Some(ask) = wait::served(&code) {
      serve_wait(runtime, &running, ask, conversation_id, &api, cx).await
    } else {
      Ok(busy_result(&running))
    };
  }

  let signal = cx
    .abort_signal()
    .map(|signal| KernelAbortSignal::from_token(signal.cancellation_token()));
  let boot_started = tokio::time::Instant::now();
  let (manager, showed_stage) = match ensure_kernel(&kernel, &api, signal, cx).await {
    Ok(manager) => manager,
    Err(error) => return kernel_failure(cx, &error),
  };
  let mut running = showed_stage.then(|| {
    let details = JsonValue::from(json!({ "status": "running" }));
    publish_details(&api, cx, details, "python running status not published").shared()
  });
  deliver_boot_notices(&kernel, &api, cx, &mut running).await?;
  if let Some(error) = aborted(cx) {
    return Err(error);
  }

  let job_id = JobId::new(format!("cell-{}", uuid::Uuid::new_v4().simple()))
    .map_err(|error| SessionError::error(error.to_string()))?;
  let job = CellJob::new(job_id);
  let job_signal = KernelAbortSignal::new();
  let cell_output = Arc::new(BoundedOutput::in_session(
    runtime.deps.storage_dir.as_deref(),
    &api.task_id().to_string(),
    api.truncation(),
  ));
  let accounted_output = Arc::new(Mutex::new(0u64));
  let output_failure: Arc<Mutex<Option<SessionError>>> = Arc::default();
  let detached_job: Arc<OnceLock<Job>> = Arc::default();
  let on_stream: StreamCallback = {
    let api = Arc::clone(&api);
    let cell_output = Arc::clone(&cell_output);
    let failure = Arc::clone(&output_failure);
    let accounted_output = Arc::clone(&accounted_output);
    let detached_job = Arc::clone(&detached_job);
    let running = running.clone();
    Arc::new(move |chunk: String, _stream: StreamName| {
      let api = Arc::clone(&api);
      let cell_output = Arc::clone(&cell_output);
      let failure = Arc::clone(&failure);
      let detached_job = Arc::clone(&detached_job);
      let accounted_output = Arc::clone(&accounted_output);
      let pending = running.as_ref().filter(|ack| ack.peek().is_none()).cloned();
      Box::pin(async move {
        if let Some(ack) = pending {
          ack.await;
        }
        cell_output.push(&chunk).await;
        let detached = {
          let mut written = accounted_output
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
          *written += chunk.len() as u64;
          detached_job.get().cloned()
        };
        if let Some(detached) = detached {
          detached.record(JobEvent::Output(chunk.len() as u64));
          return;
        }
        if let Err(error) = api.output(ToolOutputChunk::Text(&chunk), None) {
          failure
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get_or_insert(error);
        }
      })
    })
  };
  let on_late_sent_agent_message = runtime.deps.late_agent_message.as_ref().map(|sink| {
    let sink = Arc::clone(sink);
    let call_id = api.call_id().to_owned();
    Arc::new(move |message| sink(&call_id, message)) as LateSentAgentMessageCallback
  });
  let mut execution = {
    let manager = manager.clone();
    let opts = ExecuteOptions {
      signal: Some(job_signal.clone()),
      output: OutputSink::Forward(on_stream),
      on_result: Some(Arc::new({
        let output = Arc::clone(&cell_output);
        move |text, first| {
          let output = Arc::clone(&output);
          Box::pin(async move {
            if first {
              output.push_part(&text).await;
            } else {
              output.push(&text).await;
            }
          })
        }
      })),
      call: Some(Arc::clone(&api)),
      on_late_sent_agent_message,
      job: Some(job.clone()),
      ..ExecuteOptions::default()
    };
    tokio::spawn(async move { manager.execute(&code, opts).await })
  };
  if let Some(ack) = running {
    ack.await;
  }
  deadline += boot_started.elapsed();
  let mut holds = manager.blocking_waits();
  let waited = loop {
    let waited = tokio::select! {
        waited = jobs::wait_until(deadline, &mut execution) => waited,
        () = call_aborted(cx) => {
            job_signal.abort();
            Wait::Settled((&mut execution).await)
        }
    };
    if matches!(waited, Wait::Detached) && *holds.borrow_and_update() > 0 {
      tokio::select! {
          joined = &mut execution => break Wait::Settled(joined),
          () = holds.wait_for(|held| *held == 0).map(drop) => {
              deadline = tokio::time::Instant::now() + budget;
          }
          () = call_aborted(cx) => {
              job_signal.abort();
              break Wait::Settled((&mut execution).await);
          }
      }
      continue;
    }
    break waited;
  };
  let executed = match waited {
    Wait::Settled(joined) => joined,
    Wait::Detached => {
      let record = runtime
        .deps
        .jobs
        .record_start(job.id().clone(), JobKind::Cell, label)
        .await
        .inspect_err(|_| job_signal.abort())?;
      let cell_job = {
        let written = accounted_output
          .lock()
          .unwrap_or_else(PoisonError::into_inner);
        let cell_job = runtime.deps.jobs.start(
          record,
          JobSpec {
            truncation: api.truncation(),
            written: *written,
            kill: {
              let signal = job_signal.clone();
              Box::new(move |_| signal.abort())
            },
          },
        );
        let _ = detached_job.set(cell_job.clone());
        job.detach();
        cell_job
      };
      let settle = kernel.jobs.start(cell_job);
      let detached_id = job.id().clone();
      let partial_output = Arc::clone(&cell_output);
      let (snapshot_done, snapshot_ready) = tokio::sync::oneshot::channel::<()>();
      let sink = runtime.deps.job_settled.clone();
      let job_id = job.id().clone();
      tokio::spawn(async move {
        let _ = snapshot_ready.await;
        let joined = execution.await;
        let (status, output) = settle_detached(joined, &cell_output, &kernel).await;
        tracing::debug!(job = %job_id, status = status.as_str(), "detached cell settled");
        settle.settle(status, output, sink.as_ref());
      });
      let (partial, bounded) = partial_output.projection().await;
      let _ = snapshot_done.send(());
      return Ok(detached_result(&detached_id, budget, partial, bounded));
    }
  };
  let result = match executed {
    Ok(Ok(result)) => result,
    Ok(Err(error)) => return kernel_failure(cx, &error),
    Err(error) => return Err(SessionError::error(task_failure(&error))),
  };
  if let Some(error) = output_failure
    .lock()
    .unwrap_or_else(PoisonError::into_inner)
    .take()
  {
    return Err(aborted(cx).unwrap_or(error));
  }
  let (text, diagnostics) = settled_projection(&result, &cell_output, &kernel).await;
  let mut settled = tool_result(&result, text);
  settled.diagnostics = (!diagnostics.is_empty()).then_some(diagnostics);
  Ok(settled)
}

async fn settled_projection(
  result: &ExecuteResult,
  cell_output: &BoundedOutput,
  kernel: &ConversationKernel,
) -> (String, Vec<ToolDiagnostic>) {
  let mut diagnostics = Vec::new();
  if result.status == ExecuteStatus::Error {
    if let Some(error) = &result.error {
      cell_output.push_part(&error.traceback.join("\n")).await;
    }
  }
  if let Some(background) = &result.background_output {
    let lines = if background.text.is_empty() {
      None
    } else {
      Some(cell_output.push_part(&background.text).await)
    };
    let omitted = (background.dropped_bytes > 0).then_some(OmittedOutput {
      bytes: background.dropped_bytes as u64,
      lines: background.dropped_newlines as u64,
      at: OmittedAt::End,
    });
    diagnostics.push(ToolDiagnostic {
      severity: if omitted.is_some() {
        ToolDiagnosticSeverity::Warn
      } else {
        ToolDiagnosticSeverity::Info
      },
      code: Some("background_output".to_owned()),
      message: "Output from background work, not from this cell.".to_owned(),
      omitted,
      artifact: None,
      lines,
    });
  }
  let (text, bounded) = cell_output.projection().await;
  diagnostics.extend(bounded);
  if result.status == ExecuteStatus::Killed {
    let snapshot_exists = kernel
      .snapshot_dir
      .as_deref()
      .is_some_and(|dir| snapshot_path_in(dir).exists());
    let revival = if snapshot_exists {
      "The next cell starts a new kernel that revives the last namespace snapshot and lists the names it restored."
    } else {
      "No namespace snapshot exists, so the next cell starts a new kernel with an empty namespace."
    };
    diagnostics.push(ToolDiagnostic {
            severity: ToolDiagnosticSeverity::Warn,
            code: Some("kernel_killed".to_owned()),
            message: format!(
                "The cell ignored the interrupt for {KERNEL_ABORT_GRACE_MS} ms, so the Python kernel was killed. \
                 The cell's effects are unknown: it may have partially run. \
                 Lost with the kernel: namespace changes made after the last snapshot, threads, asyncio tasks, \
                 background bash() processes, and open files and connections. {revival}"
            ),
            omitted: None,
            artifact: None,
            lines: None,
        });
  }
  (text, diagnostics)
}

fn task_failure(error: &tokio::task::JoinError) -> String {
  format!("the cell's task failed: {error}")
}

async fn settle_detached(
  joined: Result<anyhow::Result<ExecuteResult>, tokio::task::JoinError>,
  cell_output: &BoundedOutput,
  kernel: &ConversationKernel,
) -> (ExecuteStatus, String) {
  let failure = match joined {
    Ok(Ok(result)) => {
      let (text, diagnostics) = settled_projection(&result, cell_output, kernel).await;
      return (result.status, with_diagnostics(text, &diagnostics));
    }
    Ok(Err(error)) => format!("{error:#}"),
    Err(error) => task_failure(&error),
  };
  cell_output.push_part(&failure).await;
  let (text, bounded) = cell_output.projection().await;
  (
    ExecuteStatus::Error,
    with_diagnostics(text, bounded.as_slice()),
  )
}

pub(crate) fn with_diagnostics(mut text: String, diagnostics: &[ToolDiagnostic]) -> String {
  for diagnostic in diagnostics {
    const SEVERITIES: [&str; 3] = ["info", "warn", "error"];
    let severity = SEVERITIES[diagnostic.severity as usize];
    let bound = describe_bound(diagnostic.omitted.as_ref(), diagnostic.artifact.as_deref());
    let _infallible = write!(text, "\n[{severity}] {} {bound}", diagnostic.message);
  }
  text
}

fn detached_result(
  job: &JobId,
  budget: Duration,
  partial: String,
  bounded: Option<ToolDiagnostic>,
) -> ToolExecutionResult {
  let budget_ms = budget.as_millis();
  let mut diagnostics: Vec<ToolDiagnostic> = bounded.into_iter().collect();
  diagnostics.push(ToolDiagnostic {
        severity: ToolDiagnosticSeverity::Info,
        code: Some("detached".to_owned()),
        message: format!(
            "The cell outlived the {budget_ms} ms blocking budget and continues as job {job}, \
             holding the kernel until it ends; a python call before then is answered busy. Its \
             result arrives on its own as a [job-settled job:{job}] message: never poll. Meanwhile \
             `read`, `grep`, `glob`, `edit` and the `bash` tool work without the kernel: do the work \
             that does not need this result. If blocked, run `await jobs.wait(\"{job}\")` alone in \
             a Python cell."
        ),
        omitted: None,
        artifact: None,
        lines: None,
    });
  ToolExecutionResult {
    output: Some(vec![UserContentBlock::Text(TextContent::new(partial))]),
    is_error: Some(false),
    details: Some(JsonValue::from(json!({
        "status": "detached",
        "job": { "id": job.as_str(), "kind": "cell" },
        "kernelRestarted": false,
        "durationMs": u64::try_from(budget_ms).unwrap_or(u64::MAX),
    }))),
    diagnostics: Some(diagnostics),
    ..ToolExecutionResult::default()
  }
}

fn busy_result(running: &Job) -> ToolExecutionResult {
  let job = running.id();
  let label = running.label();
  let elapsed = running.elapsed().as_secs();
  let (minutes, seconds) = (elapsed / 60, elapsed % 60);
  ToolExecutionResult {
    output: Some(vec![UserContentBlock::Text(TextContent::new(format!(
      "Not run: job {job} holds the kernel (\"{label}\", running {minutes}m {seconds:02}s). \
       Use `read`, `grep`, `glob`, `edit` or the `bash` tool meanwhile. The result arrives \
       automatically. If blocked, run `await jobs.wait(\"{job}\")` alone in a Python cell."
    )))]),
    is_error: Some(true),
    details: Some(JsonValue::from(json!({
        "status": "busy",
        "job": { "id": job.as_str(), "kind": "cell" },
        "kernelRestarted": false,
    }))),
    ..ToolExecutionResult::default()
  }
}

async fn serve_wait(
  runtime: &RlmRuntime,
  holder: &Job,
  ask: wait::Ask,
  conversation: eukhe_durable::types::ConversationId,
  api: &Arc<dyn ToolExecutionApi>,
  cx: &Context,
) -> SessionResult<ToolExecutionResult> {
  let waiting = JsonValue::from(json!({
      "status": "waiting",
      "job": {
          "id": holder.id().as_str(),
          "label": holder.label(),
          "startedAtMs": holder.started_at_ms(),
      },
  }));
  publish_details(api, cx, waiting, "python waiting status not published").await;
  match wait::wait(runtime, conversation, ask, None, call_aborted(cx)).await {
    Ok(wait::Ended::Cancelled) => {
      Err(aborted(cx).unwrap_or_else(|| SessionError::error("aborted")))
    }
    Ok(ended) => Ok(ToolExecutionResult {
      output: Some(vec![UserContentBlock::Text(TextContent::new(
        wait::served_text(&ended, holder),
      ))]),
      is_error: Some(false),
      details: Some(JsonValue::from(json!({
          "version": PYTHON_VERSION,
          "status": "ok",
          "served": { "holder": holder.id().as_str() },
          "kernelRestarted": false,
      }))),
      ..ToolExecutionResult::default()
    }),
    Err(error) => Ok(error_result(format!("RuntimeError: {error}"))),
  }
}

fn publish_details(
  api: &Arc<dyn ToolExecutionApi>,
  cx: &Context,
  details: JsonValue,
  failure: &'static str,
) -> impl Future<Output = ()> + Send + 'static {
  let committed = api.details(details, cx);
  async move {
    if let Err(error) = committed.await {
      tracing::debug!(%error, "{failure}");
    }
  }
}

async fn ensure_kernel(
  kernel: &ConversationKernel,
  api: &Arc<dyn ToolExecutionApi>,
  signal: Option<KernelAbortSignal>,
  cx: &Context,
) -> anyhow::Result<(ReplKernelManager, bool)> {
  let (progress_tx, mut progress_rx) = tokio::sync::mpsc::unbounded_channel::<String>();
  let on_progress: KernelBootstrapProgressHandler = Arc::new(move |message: &str| {
    let _unobserved = progress_tx.send(message.to_owned());
  });
  let ensure = kernel.provisioner.ensure(Some(on_progress), signal);
  futures::pin_mut!(ensure);
  let mut showed_stage = false;
  let manager = loop {
    tokio::select! {
        biased;
        manager = &mut ensure => break manager,
        message = progress_rx.recv() => {
            let Some(message) = message else {
                break ensure.await;
            };
            let details = JsonValue::from(json!({ "status": "starting", "message": message }));
            let publish = publish_details(api, cx, details, "python startup progress not published");
            if showed_stage {
                tokio::select! {
                    biased;
                    manager = &mut ensure => break manager,
                    () = publish => {}
                }
            } else {
                publish.await;
                showed_stage = true;
            }
        }
    }
  };
  manager.map(|manager| (manager, showed_stage))
}

async fn deliver_boot_notices(
  kernel: &ConversationKernel,
  api: &Arc<dyn ToolExecutionApi>,
  cx: &Context,
  running: &mut Option<impl Future<Output = ()>>,
) -> SessionResult<()> {
  let notices = kernel.take_notices();
  if notices.is_empty() {
    return Ok(());
  }
  if let Some(ack) = running.take() {
    ack.await;
  }
  let conversation_id = api.conversation_id();
  let drafts = notices
    .into_iter()
    .map(super::CustomNotice::into_draft)
    .collect::<Result<Vec<_>, _>>()?;
  api
    .commit(
      move |tx| super::append_drafts(tx, conversation_id, drafts),
      cx,
    )
    .await
}

fn image_block(attachment: &KernelAttachment) -> Option<UserContentBlock> {
  IMAGE_MIME_TYPES
    .contains(&attachment.mime_type.as_str())
    .then(|| {
      UserContentBlock::Image(ImageContent {
        data: attachment.data.clone(),
        mime_type: attachment.mime_type.clone(),
      })
    })
}

pub(crate) fn tool_result(result: &ExecuteResult, text: String) -> ToolExecutionResult {
  let mut content = vec![UserContentBlock::Text(TextContent::new(text))];
  content.extend(result.attachments.iter().flatten().filter_map(image_block));
  let mut details = json!({
      "version": PYTHON_VERSION,
      "status": result.status.as_str(),
      "kernelRestarted": false,
  });
  details["durationMs"] = json!(result.duration_ms);
  if let Some(bash) = &result.bash_commands {
    details["bashCommands"] = json!({
        "first": bash.first,
        "count": bash.count,
        "lines": bash.lines,
    });
  }
  if let Some(error) = &result.error {
    details["error"] = json!({
        "ename": error.ename,
        "evalue": error.evalue,
    });
    details["errorEname"] = json!(error.ename);
  }
  if let Some(sent) = result
    .sent_agent_messages
    .as_ref()
    .filter(|sent| !sent.is_empty())
  {
    details["sentAgentMessages"] = json!(sent
      .iter()
      .map(KernelSentAgentMessage::to_json)
      .collect::<Vec<_>>());
  }
  ToolExecutionResult {
    output: Some(content),
    is_error: Some(result.status != ExecuteStatus::Ok),
    details: Some(JsonValue::from(details)),
    ..ToolExecutionResult::default()
  }
}
