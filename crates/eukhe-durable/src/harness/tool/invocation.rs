use std::sync::{Arc, Mutex, PoisonError};
use std::time::Instant;

use eukhe_ai::models::Models;
use eukhe_ai::utils::validation::check_value;
use eukhe_bend::rules::tool_call::{CallJournal, Ending};
use eukhe_chord::context::{await_with_context, Context};
use eukhe_chord::json::{copy_json, from_json, JsonValue};
use eukhe_types::pi_ai::{JsonObject as PiJsonObject, JsonValue as PiJsonValue, Usage};
use eukhe_types::platform::kill_point::kill_point;
use futures::future::{BoxFuture, Shared};
use futures::FutureExt;

use super::nested::{
  check_key, commit_task, fallback_result, output_value, start_nested_call, NestedCallRequest,
  NestedResultState, NESTED_RESULT_DOC,
};
use super::result::{bound_content, text_output, tool_diagnostic, truncated, ToolEnding};
use super::{
  effect_of, settle, Repair, Runtime, ToolTaskCheckpoint, ToolTaskInput, ToolTaskResult,
};
use crate::env::{ExecutionEnv, ShellOutputSkip, ShellOutputWindow};
use crate::harness::effects::EffectKind;
use crate::harness::live::SlotProgress;
use crate::harness::output::{OutputBuffer, Progress, Truncation, PROGRESS_BYTES_PER_SECOND};
use crate::harness::types::{
  Agent, ConversationHandle, ExecuteToolOptions, InvocationTaskOptions, NestedToolExecutionResult,
  OutputRetain, RegistrySnapshot, RetainedOutput, ToolCommitChange, ToolDiagnostic,
  ToolExecutionApi, ToolExecutionResult, ToolHookCall, ToolHooks, ToolOutputChunk,
  ToolRegistration, ToolReplay,
};
use crate::harness::usage::add_usage;
use crate::session::{SessionError, SessionResult};
use crate::tasks::{AnyTask, NextTaskState, SettledTask};
use crate::types::DocumentSource;
use crate::types::{
  AnyTaskRecord, ConversationId, DocumentReaderExt, TaskId, TaskOptions, TaskOwnership,
};

struct Reported {
  output: OutputBuffer,
  diagnostics: Vec<ToolDiagnostic>,
  details: Option<JsonValue>,
  usage: Option<Usage>,
}

impl Reported {
  fn progress(&mut self) -> SlotProgress {
    let snapshot = self.output.snapshot();
    SlotProgress {
      output: (!snapshot.text.is_empty()).then_some(snapshot.text),
      dropped_bytes: (snapshot.dropped_bytes > 0).then_some(snapshot.dropped_bytes as u64),
      dropped_lines: (snapshot.dropped_lines > 0).then_some(snapshot.dropped_lines as u64),
      details: self.details.clone(),
      diagnostics: (!self.diagnostics.is_empty()).then(|| self.diagnostics.clone()),
      usage: self.usage,
    }
  }
}

fn combined_usage(reported: Option<Usage>, own: Option<Usage>) -> Option<Usage> {
  match (reported, own) {
    (Some(mut total), Some(usage)) => {
      add_usage(&mut total, &usage);
      Some(total)
    }
    (reported, own) => reported.or(own),
  }
}

type Admission = Shared<BoxFuture<'static, SessionResult<TaskId>>>;

struct Journal {
  call: CallJournal,
  admissions: Vec<Admission>,
  sequence: u64,
}

struct Reporting {
  reported: Arc<Mutex<Reported>>,
  progress: Progress,
  truncation: Truncation,
  journal: Mutex<Journal>,
  call_id: String,
}

impl Reporting {
  fn journal(&self) -> std::sync::MutexGuard<'_, Journal> {
    self.journal.lock().unwrap_or_else(PoisonError::into_inner)
  }

  fn settled_error(&self) -> SessionError {
    SessionError::error(format!("Tool call {} has settled", self.call_id))
  }

  fn report<T>(&self, store: impl FnOnce(&mut Journal) -> SessionResult<T>) -> SessionResult<T> {
    let mut journal = self.journal();
    if !journal.call.report() {
      return Err(self.settled_error());
    }
    store(&mut journal)
  }

  fn lock(&self) -> std::sync::MutexGuard<'_, Reported> {
    self.reported.lock().unwrap_or_else(PoisonError::into_inner)
  }
}

fn publish_progress(runtime: &Runtime, reported: &Arc<Mutex<Reported>>, enabled: bool) -> Progress {
  let live = runtime.backend().live_progress();
  let task_id = runtime.task_id().erase();
  if enabled {
    let reported = Arc::clone(reported);
    live.start(
      runtime.conversation_id(),
      task_id,
      Box::new(move || {
        reported
          .lock()
          .unwrap_or_else(PoisonError::into_inner)
          .progress()
      }),
    );
  }
  let report_runtime = runtime.clone();
  Progress::new(
    Box::new(move || futures::future::ready(Ok(live.publish(task_id))).boxed()),
    Box::new(move |error| {
      let _ended = report_runtime.report(error);
    }),
    runtime.settings().progress.output_interval_ms,
  )
}

struct ToolInvocation {
  runtime: Runtime,
  reporting: Arc<Reporting>,
  output_window: Option<ShellOutputWindow>,
  env: Option<Arc<dyn ExecutionEnv>>,
  resumes: bool,
  effect: EffectKind,
}

impl DocumentSource for ToolInvocation {
  type Source = Runtime;

  fn documents(&self) -> &Self::Source {
    &self.runtime
  }
}

impl ToolExecutionApi for ToolInvocation {
  fn task_id(&self) -> TaskId {
    self.runtime.task_id().erase()
  }

  fn conversation_id(&self) -> ConversationId {
    self.runtime.conversation_id()
  }

  fn call_id(&self) -> &str {
    &self.reporting.call_id
  }

  fn registry(&self) -> RegistrySnapshot {
    self.runtime.registry()
  }

  fn agent(&self, cx: &Context) -> BoxFuture<'static, SessionResult<Arc<Agent>>> {
    self.runtime.agent(cx)
  }

  fn models(&self) -> Models {
    self.runtime.models()
  }

  fn retained_output(&self) -> SessionResult<RetainedOutput> {
    let retained = self
      .reporting
      .report(|_| Ok(self.reporting.lock().output.snapshot()))?;
    Ok(RetainedOutput {
      truncated: retained.dropped_bytes > 0,
      text: retained.text,
    })
  }

  fn env(&self) -> Option<Arc<dyn ExecutionEnv>> {
    self.env.clone()
  }

  fn output(
    &self,
    chunk: ToolOutputChunk<'_>,
    skipped: Option<ShellOutputSkip>,
  ) -> SessionResult<()> {
    let changed = self.reporting.report(|_| {
      self
        .reporting
        .lock()
        .output
        .push(chunk, skipped.as_ref())
        .map_err(SessionError::other)
    })?;
    if changed {
      self.reporting.progress.mark();
    }
    Ok(())
  }

  fn output_window(&self) -> Option<ShellOutputWindow> {
    self.output_window
  }

  fn truncation(&self) -> Truncation {
    self.reporting.truncation
  }

  fn diagnostic(&self, diagnostic: ToolDiagnostic) -> SessionResult<()> {
    self.reporting.report(|_| {
      self.reporting.lock().diagnostics.push(diagnostic);
      Ok(())
    })?;
    self.reporting.progress.mark();
    Ok(())
  }

  fn usage(&self, usage: Usage) -> SessionResult<()> {
    self.reporting.report(|_| {
      let mut reported = self.reporting.lock();
      reported.usage = combined_usage(reported.usage, Some(usage));
      Ok(())
    })
  }

  fn details(&self, value: JsonValue, cx: &Context) -> BoxFuture<'static, SessionResult<()>> {
    let stored = self.reporting.report(|_| {
      if let Some(signal) = cx.abort_signal() {
        signal.throw_if_aborted().map_err(SessionError::Aborted)?;
      }
      self.reporting.lock().details = Some(copy_json(&value));
      Ok(())
    });
    if let Err(error) = stored {
      return futures::future::ready(Err(error)).boxed();
    }
    let committed = self.reporting.progress.mark_and_wait();
    let cx = cx.clone();
    async move {
      await_with_context(committed, &cx)
        .await
        .map_err(SessionError::Aborted)?
    }
    .boxed()
  }

  fn commit_erased(
    &self,
    change: ToolCommitChange,
    cx: &Context,
  ) -> BoxFuture<'static, SessionResult<()>> {
    self.runtime.commit(
      move |tx, _current| async move {
        change(tx).await?;
        Ok(None)
      },
      cx,
    )
  }

  fn memo(&self, name: &str, cx: &Context) -> BoxFuture<'static, SessionResult<Option<JsonValue>>> {
    self.runtime.backend().memo(name, cx)
  }

  fn memo_or_store(
    &self,
    name: &str,
    candidate: JsonValue,
    cx: &Context,
  ) -> BoxFuture<'static, SessionResult<JsonValue>> {
    self.runtime.backend().memo_or_store(name, candidate, cx)
  }

  fn probe(&self, record: JsonValue, cx: &Context) -> BoxFuture<'static, SessionResult<()>> {
    if let Err(error) = self.reporting.report(|_| Ok(())) {
      return futures::future::ready(Err(error)).boxed();
    }
    let committed = self.runtime.commit(
      move |_tx, current| async move {
        let mut checkpoint = current.checkpoint;
        let ToolTaskCheckpoint::Execute { probe, .. } = &mut checkpoint else {
          return Err(SessionError::error(
            "A tool call records a probe only after its intent",
          ));
        };
        *probe = Some(record);
        Ok(Some(NextTaskState::Running { checkpoint }))
      },
      cx,
    );
    let point = if starts_at_probe(self.effect) {
      "started"
    } else {
      "probed"
    };
    let effect = self.effect.name();
    async move {
      committed.await?;
      kill_point(effect, point);
      Ok(())
    }
    .boxed()
  }

  fn create_task_erased(
    &self,
    task: AnyTask,
    input: JsonValue,
    options: InvocationTaskOptions,
    cx: &Context,
  ) -> BoxFuture<'static, SessionResult<TaskId>> {
    let abandon_on_restart = options.abandon_on_restart.or_else(|| {
      (matches!(options.ownership, TaskOwnership::Task { .. }) && !self.resumes).then_some(true)
    });
    commit_task(
      &self.runtime,
      cx,
      "Task creation committed without an ID",
      move |tx| async move {
        let options = TaskOptions {
          ownership: options.ownership,
          conversation_id: None,
          background: options.background,
          abandon_on_restart,
        };
        tx.create_task(task.as_definition_ref(), input, options)
          .await
      },
    )
  }

  fn get_task(
    &self,
    id: TaskId,
    cx: &Context,
  ) -> BoxFuture<'static, SessionResult<Option<AnyTaskRecord>>> {
    self.runtime.backend().get_task(id, cx)
  }

  fn wait_for_task(
    &self,
    id: TaskId,
    cx: &Context,
  ) -> BoxFuture<'static, SessionResult<SettledTask>> {
    self.runtime.backend().wait_for_task(id, cx)
  }

  fn conversation(
    &self,
    id: ConversationId,
    cx: &Context,
  ) -> BoxFuture<'static, SessionResult<Option<Arc<dyn ConversationHandle>>>> {
    self.runtime.conversation(id, cx)
  }

  fn execute_tool(
    &self,
    name: &str,
    args: PiJsonObject,
    cx: &Context,
    options: ExecuteToolOptions,
  ) -> BoxFuture<'static, SessionResult<NestedToolExecutionResult>> {
    let admitted = self.reporting.report(|journal| {
      let key = if let Some(key) = options.key {
        check_key(&key)?;
        key
      } else {
        journal.sequence += 1;
        journal.sequence.to_string()
      };
      let request = NestedCallRequest {
        parent_call_id: self.reporting.call_id.clone(),
        name: name.to_owned(),
        args,
        key,
        progress: options.progress,
        abandon_on_restart: !self.resumes,
      };
      let admission = start_nested_call(&self.runtime, request, cx).shared();
      journal.admissions.push(admission.clone());
      Ok(admission)
    });
    let admission = match admitted {
      Ok(admission) => admission,
      Err(error) => return futures::future::ready(Err(error)).boxed(),
    };
    let (runtime, cx, name) = (self.runtime.clone(), cx.clone(), name.to_owned());
    async move {
      let id = admission.await?;
      let settled = runtime
        .wait_for_task(TaskId::<ToolTaskResult>::from_number(id.get()), &cx)
        .await?;
      let caller = runtime.task_id().erase();
      let stored = runtime
        .snapshot(&NESTED_RESULT_DOC, (caller, &id.to_string()), &cx)
        .await?;
      match stored {
        Some(stored) => Ok(from_json::<NestedResultState>(&JsonValue::Object(stored))?.result),
        None => Ok(fallback_result(id, &name, &settled.outcome)),
      }
    }
    .boxed()
  }
}

fn starts_at_probe(effect: EffectKind) -> bool {
  match effect {
    EffectKind::Write => true,
    EffectKind::Tool
    | EffectKind::Request
    | EffectKind::Job
    | EffectKind::Spawn
    | EffectKind::Fire
    | EffectKind::Message => false,
  }
}

fn reporting_for(
  runtime: &Runtime,
  input: &ToolTaskInput,
  call: &ToolHookCall,
  tool: &ToolRegistration,
  journal: CallJournal,
) -> (Arc<Reporting>, Option<ShellOutputWindow>) {
  let truncation = tool.truncation;
  let reported = Arc::new(Mutex::new(Reported {
    output: OutputBuffer::new(truncation),
    diagnostics: Vec::new(),
    details: None,
    usage: None,
  }));
  let publishes = match input {
    ToolTaskInput::Model { .. } => true,
    ToolTaskInput::Nested { progress, .. } => *progress != Some(false),
  };
  let reporting = Arc::new(Reporting {
    progress: publish_progress(runtime, &reported, publishes),
    reported,
    truncation,
    journal: Mutex::new(Journal {
      call: journal,
      admissions: Vec::new(),
      sequence: 0,
    }),
    call_id: call.id.clone(),
  });
  let output_window = truncation
    .limits()
    .filter(|limits| limits.retain == OutputRetain::Tail)
    .map(|limits| ShellOutputWindow {
      max_bytes: limits.max_bytes as u64,
      max_lines: limits.max_lines as u64,
      min_interval_ms: runtime.settings().progress.output_interval_ms,
      bytes_per_second: PROGRESS_BYTES_PER_SECOND,
    });
  (reporting, output_window)
}

#[expect(
  clippy::too_many_arguments,
  reason = "the call, its tool and arguments, and the journal it began"
)]
pub(super) async fn run(
  runtime: &Runtime,
  input: &ToolTaskInput,
  call: &ToolHookCall,
  tool: &ToolRegistration,
  args: PiJsonObject,
  repairs: Vec<Repair>,
  journal: CallJournal,
  cx: &Context,
) -> SessionResult<()> {
  let (reporting, output_window) = reporting_for(runtime, input, call, tool, journal);
  reporting
    .lock()
    .diagnostics
    .extend(repairs.iter().map(Repair::diagnostic));

  let mut duration_ms = None;
  let effect = effect_of(tool);
  let executed = match runtime.env(cx).await {
    Ok(env) => {
      let api = Arc::new(ToolInvocation {
        runtime: runtime.clone(),
        reporting: Arc::clone(&reporting),
        output_window,
        env,
        resumes: tool.replay == Some(ToolReplay::Safe),
        effect,
      });
      if !starts_at_probe(effect) {
        kill_point(effect.name(), "started");
      }
      let started = Instant::now();
      let executed = (tool.execute)(PiJsonValue::Object(args), api, cx.clone()).await;
      duration_ms = Some(elapsed_ms(started));
      executed
    }
    Err(error) => Err(error),
  };
  let aborted = runtime.signal().aborted();
  let ending = reporting
    .journal()
    .call
    .end(executed, aborted)
    .ok_or_else(|| reporting.settled_error())?;
  let (ending, result) = match ending {
    Ending::Finished(result) => (ToolEnding::Completed, result),
    Ending::Failed(error) => (
      ToolEnding::Failed {
        message: format!("Tool {} threw", call.name),
      },
      ToolExecutionResult {
        is_error: Some(true),
        diagnostics: Some(vec![tool_diagnostic("tool_error", &error.to_string())]),
        ..ToolExecutionResult::default()
      },
    ),
    Ending::Cancelled(error) => {
      for waiter in reporting.progress.stop().await {
        let _gone = waiter.send(Err(error.clone()));
      }
      return Err(error);
    }
  };
  let admissions = std::mem::take(&mut reporting.journal().admissions);
  futures::future::join_all(admissions).await;
  let ended = reporting.lock().output.end();
  if let Err(error) = ended {
    reporting
      .lock()
      .diagnostics
      .push(tool_diagnostic("output_too_large", &error.to_string()));
  }
  let pending = reporting.progress.stop().await;
  let settled = async {
    let settled = final_result(runtime, input, call, tool, result, &reporting, cx).await?;
    settle(
      runtime,
      input,
      call,
      ending,
      move |_| settled,
      None,
      cx,
      duration_ms,
    )
    .await
  }
  .await;
  if settled.is_ok() {
    kill_point(effect.name(), "finished");
  }
  for waiter in pending {
    let _gone = waiter.send(settled.clone());
  }
  settled
}

#[expect(
  clippy::cast_possible_truncation,
  clippy::cast_sign_loss,
  reason = "an execution time is a small non-negative number of milliseconds"
)]
fn elapsed_ms(started: Instant) -> u64 {
  (started.elapsed().as_secs_f64() * 1000.0).round() as u64
}

async fn final_result(
  runtime: &Runtime,
  input: &ToolTaskInput,
  call: &ToolHookCall,
  tool: &ToolRegistration,
  mut result: ToolExecutionResult,
  reporting: &Reporting,
  cx: &Context,
) -> SessionResult<ToolExecutionResult> {
  let mut harness = Vec::new();
  let retained = {
    let mut state = reporting.lock();
    let retained = result.output.is_none().then(|| {
      let snapshot = state.output.snapshot();
      let output = text_output(&snapshot.text);
      result.output = Some(output.clone());
      (output, snapshot.dropped_lines, snapshot.dropped_bytes)
    });
    result.details = result.details.or_else(|| state.details.clone());
    let mut diagnostics = state.diagnostics.clone();
    diagnostics.extend(result.diagnostics.unwrap_or_default());
    result.diagnostics = Some(diagnostics);
    result.usage = combined_usage(state.usage, result.usage);
    retained
  };
  let current = Mutex::new(result);
  let hook_api = runtime.hook_api();
  runtime
    .hooks()
    .each(
      |hooks: &ToolHooks| hooks.after_tool.clone(),
      |hook| {
        let current = &current;
        let pending = hook(
          call,
          &current.lock().unwrap_or_else(PoisonError::into_inner),
          &hook_api,
          cx,
        );
        async move {
          if let Some(replaced) = pending.await? {
            *current.lock().unwrap_or_else(PoisonError::into_inner) = replaced;
          }
          Ok(())
        }
      },
    )
    .await?;
  let mut last = current.into_inner().unwrap_or_else(PoisonError::into_inner);
  let output = last.output.take();
  let content = if let Truncation::On(limits) = reporting.truncation {
    if let Some((original, lines, bytes)) = retained {
      harness.extend(truncated(
        lines as u64,
        bytes as u64,
        limits.retain,
        output.as_ref() == Some(&original),
      ));
    }
    let bounded = bound_content(output.unwrap_or_default(), &limits);
    harness.extend(truncated(
      bounded.dropped_lines as u64,
      bounded.dropped_bytes as u64,
      limits.retain,
      true,
    ));
    bounded.content
  } else {
    output.unwrap_or_default()
  };
  let nested = matches!(input, ToolTaskInput::Nested { .. });
  if let Some(broken) = structured_output_error(tool, &last)? {
    last.structured_output = None;
    if nested {
      last.is_error = Some(true);
      harness.push(tool_diagnostic("invalid_structured_output", &broken));
    } else {
      runtime.report(SessionError::error(broken))?;
    }
  }
  if nested && tool.structured_output_schema.is_none() {
    last.structured_output = Some(output_value(&content)?);
  }
  let mut diagnostics = last.diagnostics.unwrap_or_default();
  diagnostics.extend(harness);
  Ok(ToolExecutionResult {
    output: Some(content),
    diagnostics: Some(diagnostics),
    ..last
  })
}

fn structured_output_error(
  tool: &ToolRegistration,
  result: &ToolExecutionResult,
) -> SessionResult<Option<String>> {
  let name = &tool.name;
  let Some(schema) = &tool.structured_output_schema else {
    return Ok(result.structured_output.as_ref().map(|_| {
      format!("Tool {name} returned structuredOutput but declares no structuredOutputSchema")
    }));
  };
  let Some(value) = &result.structured_output else {
    return Ok(
      (result.is_error != Some(true)).then(|| format!("Tool {name} returned no structuredOutput")),
    );
  };
  let value = from_json::<PiJsonValue>(value)?;
  let checked =
    check_value(schema, &value).map_err(|error| SessionError::error(error.to_string()))?;
  let Some(first) = checked else {
    return Ok(None);
  };
  let path = first
    .as_ref()
    .map(|error| {
      let path = &error.instance_path;
      path.strip_prefix('/').unwrap_or(path).replace('/', ".")
    })
    .filter(|path| !path.is_empty())
    .unwrap_or_else(|| "root".to_owned());
  let message = first.map_or_else(|| "invalid".to_owned(), |error| error.message);
  Ok(Some(format!(
    "Tool {name} returned structuredOutput that does not match its schema: {path}: {message}"
  )))
}
