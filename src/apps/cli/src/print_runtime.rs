use std::borrow::Cow;
use std::future::Future;
use std::io::IsTerminal;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};

use eukhe_ai::utils::text::MessageContent;
use eukhe_bend::rules::headless::{
  Exit, ExitCause, ExitFacts, Primary, Report, RunEnd, Task, TaskExit, Unanswered, Wait,
  UNJUDGED_CODE,
};
use eukhe_chord::context::{Context, BACKGROUND_CONTEXT};
use eukhe_core::acceptance::{
  format_acceptance_status, read_final_answer, seed_acceptance, session_judge, uncertified_line,
  AcceptanceReport, AnswerReading, Judge,
};
use eukhe_core::orchestration::autonomous::config::AutonomousStop;
use eukhe_core::orchestration::autonomous::{
  autonomous_state, configure_autonomous, AutonomousDocState,
};
use eukhe_core::session::pending::PendingWork;
use eukhe_core::session::submission::{HeadlessError, HeadlessPrompts};
use eukhe_core::session::SessionCommandError;
use eukhe_daemon::rpc::error::RpcModeError;
use eukhe_daemon::rpc::session::{RpcEngineError, RpcEngineRequest};
use eukhe_daemon::worker::durable_host::{CoalesceMode, EventTranslator};
use eukhe_durable::harness::{AgentEventStream, Conversation};
use eukhe_durable::session::SessionError;
use eukhe_tui::print_trace::PrintTrace;
use eukhe_types::acceptance::{AcceptanceLabel, AcceptanceState};
use eukhe_types::budget::BudgetPhase;
use eukhe_types::daemon::{SessionEvent, StreamUpdate};
use eukhe_types::pi_ai::ImageContent;
use futures::FutureExt;

use crate::headless_autonomous::autonomous_runtime_config;
use crate::headless_session::{
  open_headless_session, sessions_dir, HeadlessSession, HeadlessSessionError, Selection,
};
use crate::headless_terminal::{select_terminal_result, HeadlessPrimary, HeadlessTerminalResult};
use crate::headless_wait::{
  still_running, wait_quiescent, HeadlessWaitError, Limit, RunWatch, Settled,
};
use crate::mode::{AppMode, MissingSubsystem, RunOptions};
use crate::print_runtime::scripted_judge::ScriptedJudge;

#[derive(Debug, thiserror::Error)]
enum HeadlessModeError {
  #[error("{0}")]
  Runtime(#[source] std::io::Error),
  #[error(transparent)]
  Session(#[from] HeadlessSessionError),
  #[error("{0:#}")]
  Durable(#[from] SessionError),
  #[error("{0}")]
  Wait(#[from] HeadlessWaitError),
  #[error("{0}")]
  Exit(#[source] eukhe_bend::Error),
  #[error("{0:#}")]
  Daemon(#[source] anyhow::Error),
  #[error("{0}")]
  Rpc(#[from] RpcModeError),
  #[error("system prompt input: {0}")]
  SystemPrompt(#[source] serde_json::Error),
  #[error("appended system prompt input: {0}")]
  AppendedSystemPrompt(#[source] serde_json::Error),
  #[error("the session's budget could not be read: {0}")]
  BudgetReport(#[source] tokio::task::JoinError),
  #[error(transparent)]
  Prompt(#[from] HeadlessError),
  #[error("{NO_MODEL_REPORT}")]
  NoModel,
}

const NO_MODEL_REPORT: &str =
    "No model is available for this run: no model was named (--provider, --model) and no configured model has a provider with credentials.";

pub struct PrintRuntime;

impl crate::mode::Runtime for PrintRuntime {
  fn use_native_clients(&self) -> bool {
    true
  }

  fn run(&self, options: &RunOptions) -> Result<i32, MissingSubsystem> {
    if options.list_models.is_some() {
      crate::list_models::run(options);
      return Ok(0);
    }
    let result = match options.app_mode {
      AppMode::Print | AppMode::Json => with_print_runtime(options, |options, lease| {
        Box::pin(print_mode_main(options, lease))
      }),
      AppMode::Interactive => {
        crate::interactive_mode::run_interactive_mode(options).map_err(HeadlessModeError::Daemon)
      }
      AppMode::Daemon => crate::daemon_mode::run_daemon_mode(options.daemon_socket.as_deref())
        .map_err(HeadlessModeError::Daemon),
      AppMode::Acp => eukhe_daemon::platform::control_runtime_builder()
        .enable_all()
        .build()
        .map_err(HeadlessModeError::Runtime)
        .and_then(|runtime| runtime.block_on(acp_mode_main(options))),
      AppMode::Rpc => run_on_runtime(rpc_mode_main(options)),
    };
    Ok(result.unwrap_or_else(crate::public_command::fail))
  }
}

fn run_on_runtime(
  future: impl Future<Output = Result<i32, HeadlessModeError>>,
) -> Result<i32, HeadlessModeError> {
  crate::public_command::multi_thread_runtime()
    .map_err(HeadlessModeError::Runtime)?
    .block_on(future)
}

async fn acp_mode_main(options: &RunOptions) -> Result<i32, HeadlessModeError> {
  let socket_path = crate::interactive_mode::resolve_socket_path(options.daemon_socket.as_deref());
  let ready = crate::interactive_mode::ensure_daemon_running(
    &socket_path,
    &options.config.cwd,
    eukhe_client::daemon_build::Caller::Background,
  )
  .await
  .map_err(HeadlessModeError::Daemon)?;
  if let Some(notice) = ready.notice() {
    eprintln!("{notice}");
  }
  let options = daemon_acp_options(options, socket_path, &BACKGROUND_CONTEXT).await?;
  eukhe_daemon::acp::daemon::run_daemon_attached_acp_mode(options)
    .await
    .map_err(HeadlessModeError::Daemon)
}

async fn daemon_acp_options(
  options: &RunOptions,
  socket_path: PathBuf,
  cx: &Context,
) -> Result<eukhe_daemon::acp::daemon::DaemonAcpOptions, HeadlessModeError> {
  use eukhe_daemon::acp::daemon::{SavedSessionTarget, SessionStorage};
  let config = &options.config;
  let (storage, first_session, notice) = match crate::headless_session::select(options, cx).await? {
    Selection::Memory => (SessionStorage::Memory, None, None),
    Selection::Fresh { .. } => (SessionStorage::Saved, None, None),
    Selection::Open {
      location,
      cwd_override,
    } => {
      let opened_cwd =
        crate::headless_session::stored_cwd(&location, options, cwd_override.as_deref(), cx)
          .await?;
      (
        SessionStorage::Saved,
        Some(SavedSessionTarget {
          session_path: location.path().display().to_string(),
          cwd: opened_cwd.cwd,
        }),
        opened_cwd.notice,
      )
    }
    Selection::Fork {
      source,
      other_project,
    } => {
      let (session_id, dir, _lease) =
        crate::headless_session::fork_into_fresh(options, &source, &config.cwd, cx).await?;
      let notice = other_project.map(|other| other.forked_as(session_id));
      (
        SessionStorage::Saved,
        Some(SavedSessionTarget {
          session_path: dir.display().to_string(),
          cwd: config.cwd.clone(),
        }),
        notice,
      )
    }
  };
  if let Some(notice) = notice {
    eprintln!("eukhe: {notice}");
  }
  let mut create_config = serde_json::json!({
      "sessionDir": sessions_dir(options).display().to_string(),
  });
  for (key, value) in [
    ("provider", config.provider.as_deref()),
    ("model", config.model.as_deref()),
    (
      "thinking",
      config
        .thinking
        .map(eukhe_types::pi_ai::ModelThinkingLevel::wire_name),
    ),
  ] {
    if let Some(value) = value {
      create_config[key] = serde_json::json!(value);
    }
  }
  if let Some(system_prompt) = &config.system_prompt {
    create_config["systemPrompt"] =
      serde_json::to_value(system_prompt).map_err(HeadlessModeError::SystemPrompt)?;
  }
  if !config.append_system_prompt.is_empty() {
    create_config["appendSystemPrompt"] = serde_json::to_value(&config.append_system_prompt)
      .map_err(HeadlessModeError::AppendedSystemPrompt)?;
  }
  for (key, paths) in [
    ("skills", &config.skills),
    ("promptTemplates", &config.prompt_templates),
  ] {
    if !paths.is_empty() {
      create_config[key] = paths
        .iter()
        .map(|path| path.display().to_string())
        .collect::<Vec<_>>()
        .into();
    }
  }
  if let Some(autonomous) = &config.autonomous {
    create_config["autonomous"] = serde_json::json!(autonomous_runtime_config(autonomous));
  }
  if let Some(budget) = config.budget {
    create_config["budget"] = serde_json::json!(budget);
  }
  if let Some(acceptance) = &config.acceptance {
    create_config["acceptance"] = serde_json::json!(acceptance);
  }
  for (key, var) in [
    ("script", "EUKHE_FAUX_SCRIPT"),
    ("childScript", "EUKHE_FAUX_CHILD_SCRIPT"),
  ] {
    if let Some(path) = std::env::var_os(var) {
      create_config[key] = serde_json::Value::String(path.to_string_lossy().into_owned());
    }
  }
  Ok(eukhe_daemon::acp::daemon::DaemonAcpOptions {
    socket_path,
    product_version: crate::config::version().to_string(),
    cwd: config.cwd.clone(),
    cwd_from_flag: options.session.cwd_from_flag,
    create_config,
    storage,
    first_session,
  })
}

async fn rpc_mode_main(options: &RunOptions) -> Result<i32, HeadlessModeError> {
  let config = &options.config;
  eukhe_daemon::rpc::run_rpc_mode(eukhe_daemon::rpc::RpcOptions {
    engine_factory: rpc_engine_factory(options),
    autonomous_config: config.autonomous.as_ref().map(autonomous_runtime_config),
    acceptance: config.acceptance.clone(),
  })
  .await
  .map_err(HeadlessModeError::Rpc)
}

fn rpc_engine_factory(options: &RunOptions) -> eukhe_daemon::rpc::session::RpcEngineFactory {
  let options = Arc::new(options.clone());
  Arc::new(move |request| {
    let options = Arc::clone(&options);
    async move {
      let opened = open_headless_session(&options, request, &BACKGROUND_CONTEXT)
        .await
        .map_err(RpcEngineError::new)?;
      Ok(eukhe_daemon::rpc::session::RpcEngineHandle {
        session: opened.session,
        session_lease: opened.lease,
      })
    }
    .boxed()
  })
}

fn with_print_runtime<Ctx>(
  context: &Ctx,
  run: impl for<'a> FnOnce(
    &'a Ctx,
    &'a mut Option<eukhe_daemon::lease::SessionLease>,
  ) -> std::pin::Pin<
    Box<dyn Future<Output = Result<i32, HeadlessModeError>> + 'a>,
  >,
) -> Result<i32, HeadlessModeError> {
  let mut lease = None;
  run_on_runtime(run(context, &mut lease))
}

async fn print_mode_main(
  options: &RunOptions,
  lease: &mut Option<eukhe_daemon::lease::SessionLease>,
) -> Result<i32, HeadlessModeError> {
  let cx = &*BACKGROUND_CONTEXT;
  let mut opened = open_headless_session(options, RpcEngineRequest::Startup, cx).await?;
  *lease = opened.lease.take();
  if options.app_mode == AppMode::Print {
    if let Some(notice) = opened.session.deps().kernel_unavailable_notice() {
      eprintln!("eukhe: {notice}");
    }
  }
  let result = run_prompts(&opened, options, cx).await;
  let HeadlessSession { session, .. } = opened;
  if let Ok(session) = Arc::try_unwrap(session) {
    session.close(cx).await?;
  }
  result
}

fn prompts(options: &RunOptions) -> impl Iterator<Item = (&str, &[ImageContent])> {
  options
    .initial_message
    .iter()
    .map(|prompt| (prompt.as_str(), options.initial_images.as_slice()))
    .chain(
      options
        .messages
        .iter()
        .map(|prompt| (prompt.as_str(), &[][..])),
    )
}

enum PromptsEnd {
  Completed,
  CommandFailed(SessionCommandError),
  GaveUp {
    work: PendingWork,
    limit: Limit,
    busy: bool,
    unknown: bool,
  },
}

async fn run_prompts(
  opened: &HeadlessSession,
  options: &RunOptions,
  cx: &Context,
) -> Result<i32, HeadlessModeError> {
  let session = &opened.session;
  let json_mode = options.app_mode == AppMode::Json;
  let conversation = session.main();
  if prompts(options).next().is_some() && conversation.agent(cx).await?.model.is_none() {
    if json_mode {
      crate::json_out::print_json_error("error", "login_required", NO_MODEL_REPORT);
      return Ok(1);
    }
    return Err(HeadlessModeError::NoModel);
  }
  let harness = session.harness();
  let events = RunEvents::start(opened, &conversation, json_mode, cx).await?;
  let since = activity::newest_entry(&conversation, cx).await?;
  let autonomous_before = autonomous_state(harness, conversation.id(), cx).await?;
  let watch = RunWatch::start(opened, &conversation, cx).await?;
  let ended = drive_prompts(opened, &conversation, &watch, options, cx).await;
  session.deps().observers_settled().await;
  session.deps().runs_settled().await;
  if let Some(events) = events {
    events.finish().await;
  }
  print_run_reports(opened.reports.take(), json_mode);
  let (exit, result) = run_exit(opened, &conversation, watch, ended?, options, cx).await?;
  let TaskDecision { exit, outcome } =
    task_exit(opened, &conversation, &result, exit, since, cx).await?;
  let autonomous_after = autonomous_state(harness, conversation.id(), cx).await?;
  let stalled = no_progress_end(&autonomous_before, &autonomous_after);
  let stall = stalled.map(eukhe_core::orchestration::autonomous::config::no_progress_reason);
  let base = u64::from(exit.code).max(u64::from(stall.is_some()));
  let AcceptanceReport {
    acceptance,
    exit_code,
  } = session.acceptance_report(&conversation, base, cx).await?;
  if !acceptance.checks.is_empty() {
    eprintln!("{}", format_acceptance_status(&acceptance)?);
  }
  report_task_outcome(
    json_mode,
    outcome,
    stall.as_deref(),
    base,
    exit_code,
    &acceptance,
  );
  Ok(i32::try_from(exit_code).unwrap_or(1))
}

fn print_run_reports(reports: Vec<eukhe_types::effects::RunReport>, json_mode: bool) {
  for report in reports {
    if let Some(text) = eukhe_types::effects::run_report_text(&report) {
      eprintln!("{text}");
    }
    if json_mode {
      print_event(&SessionEvent::RunReport {
        ran: report.ran,
        unknown: report.unknown,
      });
    }
  }
}

fn no_progress_end(before: &AutonomousDocState, after: &AutonomousDocState) -> Option<u64> {
  after
    .last_stop
    .filter(|_| after.enabled && before != after)
    .and_then(|stop| {
      if let AutonomousStop::NoProgress { stalls } = stop {
        Some(stalls)
      } else {
        None
      }
    })
}

fn report_task(
  json_mode: bool,
  message: impl std::fmt::Display,
  record: impl FnOnce() -> serde_json::Value,
) {
  eprintln!("{message}");
  if json_mode {
    println!("{}", record());
  }
}

enum TaskOutcome {
  Stands,
  Incomplete {
    why: &'static str,
    remaining: Vec<String>,
  },
  Unjudged {
    reason: String,
  },
}

impl TaskOutcome {
  fn with_acceptance(self, acceptance: &AcceptanceState) -> Self {
    let (AcceptanceLabel::Failed, Some(witness)) = (acceptance.label, acceptance.counterexample())
    else {
      return self;
    };
    let mut remaining = match self {
      Self::Incomplete { remaining, .. } => remaining,
      Self::Unjudged { reason } => {
        eprintln!("{}", unjudged_text(&reason));
        Vec::new()
      }
      Self::Stands => Vec::new(),
    };
    remaining.push(crate::sanitize::text(&witness.note));
    Self::Incomplete {
      why: "the code under test fails a blind attack",
      remaining,
    }
  }
}

struct TaskDecision {
  exit: TaskExit,
  outcome: TaskOutcome,
}

fn with_acceptance(
  mut record: serde_json::Value,
  acceptance: &AcceptanceState,
) -> serde_json::Value {
  if !acceptance.checks.is_empty() {
    record["acceptance"] = serde_json::json!(acceptance);
  }
  record
}

fn report_task_outcome(
  json_mode: bool,
  outcome: TaskOutcome,
  stall: Option<&str>,
  base: u64,
  exit_code: u64,
  acceptance: &AcceptanceState,
) {
  match (outcome.with_acceptance(acceptance), stall) {
    (TaskOutcome::Incomplete { remaining, .. }, Some(stall)) => {
      let message = format!("{}\n{}", stalled_text(stall), remaining_block(&remaining));
      report_task(json_mode, message, || {
        with_acceptance(
          serde_json::json!({
            "type": "task_incomplete",
            "reason": stall,
            "remaining": remaining,
          }),
          acceptance,
        )
      });
    }
    (TaskOutcome::Incomplete { why, remaining }, None) => {
      let message = incomplete_text(why, &remaining);
      report_task(json_mode, message, || {
        with_acceptance(
          serde_json::json!({ "type": "task_incomplete", "remaining": remaining }),
          acceptance,
        )
      });
    }
    (TaskOutcome::Unjudged { reason }, Some(stall)) => {
      let message = format!(
        "{}\neukhe: the autonomous run ended, not done: {stall}",
        unjudged_text(&reason)
      );
      report_task(json_mode, message, || {
        with_acceptance(
          serde_json::json!({
            "type": "task_unjudged",
            "reason": reason,
            "stallReason": stall,
          }),
          acceptance,
        )
      });
    }
    (TaskOutcome::Unjudged { reason }, None) => {
      let message = unjudged_text(&reason);
      report_task(json_mode, message, || {
        with_acceptance(
          serde_json::json!({ "type": "task_unjudged", "reason": reason }),
          acceptance,
        )
      });
    }
    (TaskOutcome::Stands, Some(stall)) => {
      let message = stalled_text(stall);
      report_task(json_mode, message, || {
        with_acceptance(
          serde_json::json!({
            "type": "task_incomplete",
            "reason": stall,
            "remaining": [],
          }),
          acceptance,
        )
      });
    }
    (TaskOutcome::Stands, None)
      if base == 0
        && acceptance.label == AcceptanceLabel::ChecksPassedNotCertified
        && exit_code == u64::from(UNJUDGED_CODE) =>
    {
      report_task(
        json_mode,
        format_args!(
          "eukhe: {} (exit {UNJUDGED_CODE})",
          uncertified_line(acceptance)
        ),
        || serde_json::json!({ "type": "task_uncertified", "acceptance": acceptance }),
      );
    }
    (TaskOutcome::Stands, None) => {}
  }
}

async fn run_exit(
  opened: &HeadlessSession,
  conversation: &Conversation,
  watch: RunWatch,
  ended: PromptsEnd,
  options: &RunOptions,
  cx: &Context,
) -> Result<(Exit, HeadlessTerminalResult), HeadlessModeError> {
  let session = &opened.session;
  let json_mode = options.app_mode == AppMode::Json;
  let mut facts = ExitFacts {
    command_failed: false,
    wait: Wait::Quiet,
    run: RunEnd::NoRun,
    primary: Primary::Nothing,
    compaction_failed: false,
    budget_answered: false,
  };
  match ended {
    PromptsEnd::Completed => {}
    PromptsEnd::CommandFailed(error) => {
      eprintln!("{error}");
      facts.command_failed = true;
    }
    PromptsEnd::GaveUp {
      work,
      limit,
      busy,
      unknown,
    } => {
      facts.wait = match limit {
        Limit::Wait => {
          eprintln!(
            "eukhe: stopped waiting after {} ms (--wait-limit-ms); still running: {}",
            options.config.wait_limit.as_millis(),
            still_running(&work, busy, unknown)
          );
          Wait::GaveUp
        }
        Limit::BudgetDeadline => {
          eprintln!(
            "eukhe: stopped waiting at the time budget's deadline; still running: {}",
            still_running(&work, busy, unknown)
          );
          Wait::BudgetDeadline
        }
      };
    }
  }
  let mut run_detail = None;
  let mut primary_message = None;
  let mut result = HeadlessTerminalResult::default();
  if !facts.command_failed {
    (facts.run, run_detail) = watch.last_run(opened, cx).await?;
    result = select_terminal_result(conversation, cx).await?;
    if let Some(primary) = &result.primary {
      facts.primary = primary.kind();
      let print = |text: &str| println!("{}", crate::sanitize::text(text));
      match (primary, json_mode) {
        (
          HeadlessPrimary::BudgetRefused(stderr)
          | HeadlessPrimary::ProviderError(stderr)
          | HeadlessPrimary::Aborted(stderr),
          _,
        ) => {
          eprintln!("{stderr}");
          primary_message = Some(stderr.as_str());
        }
        (HeadlessPrimary::SlashOk(text), false) => print(text),
        (HeadlessPrimary::Answer(content) | HeadlessPrimary::Unfinished(content), false) => {
          print(&content.content_text(""));
        }
        (HeadlessPrimary::SlashFailed(_), _)
        | (
          HeadlessPrimary::SlashOk(_) | HeadlessPrimary::Answer(_) | HeadlessPrimary::Unfinished(_),
          true,
        ) => {}
      }
    }
    if facts.primary == Primary::BudgetRefused
      && facts.run == RunEnd::Unanswered(Unanswered::ModelError)
    {
      facts.run = RunEnd::Unanswered(Unanswered::BudgetRefused);
    }
    facts.compaction_failed = result
      .compaction_outcomes
      .iter()
      .any(|outcome| outcome.outcome == crate::headless_terminal::CompactionResult::Failed);
    if !json_mode {
      for outcome in &result.compaction_outcomes {
        eprintln!("{}", outcome.content);
      }
      for warning in &result.warnings {
        eprintln!("{warning}");
      }
    }
  }
  watch.finish().await;
  let gate = session.budget();
  let (budget, final_answer) =
    tokio::task::spawn_blocking(move || (gate.report(), gate.final_answer_delivered()))
      .await
      .map_err(HeadlessModeError::BudgetReport)?;
  let budget_ended = budget
    .as_ref()
    .is_some_and(|report| report.phase != BudgetPhase::Working);
  facts.budget_answered = final_answer && budget_ended;
  let exit = eukhe_bend::rules::headless::exit(&facts).map_err(HeadlessModeError::Exit)?;
  let state = (exit.cause == ExitCause::BudgetLimited).then_some(BUDGET_LIMITED);
  let refused = facts.primary == Primary::BudgetRefused
    || state.is_some()
    || exit.cause == ExitCause::BudgetUnanswered;
  if let Some(report) =
    budget.filter(|report| refused || budget_ended || !report.limits.is_unlimited())
  {
    let detail = eukhe_tui::budget_text::report_detail(&report, eukhe_tui::budget_text::now_ms());
    if let Some(state) = state {
      eprintln!("{detail} · {state}");
    } else {
      eprintln!("{detail}");
    }
    if json_mode {
      let event = SessionEvent::BudgetUpdate {
        budget: Some(report),
      };
      if let Some(state) = state {
        print_event_line(serde_json::to_value(&event).map(|mut line| {
          line["state"] = state.into();
          line
        }));
      } else {
        print_event(&event);
      }
    }
  }
  if let Some(runtime) = session.deps().provider_runtime.get() {
    for line in runtime.switch_report() {
      eprintln!("eukhe: {line}");
    }
  }
  match exit.cause {
    ExitCause::RunFailed(_) => {
      let detail = if run_detail.is_some() && run_detail.as_deref() == primary_message {
        None
      } else {
        Some(run_detail.as_deref().unwrap_or("no reason recorded"))
      };
      let stop = run_stop(opened, eukhe_tui::budget_text::now_ms());
      if let Some(line) = unanswered_line(&stop, detail) {
        eprintln!("{line}");
      }
    }
    ExitCause::Unfinished => eprintln!("eukhe: the run ended without a final answer"),
    ExitCause::CompactionFailed if json_mode => eprintln!("eukhe: compaction failed"),
    ExitCause::BudgetUnanswered => {
      eprintln!("eukhe: the budget ended the run before a final answer was delivered");
    }
    ExitCause::Answered
    | ExitCause::CommandFailed
    | ExitCause::GaveUp
    | ExitCause::ProviderError
    | ExitCause::Aborted
    | ExitCause::SlashFailed
    | ExitCause::CompactionFailed
    | ExitCause::BudgetLimited => {}
  }
  Ok((exit, result))
}

async fn task_exit(
  opened: &HeadlessSession,
  conversation: &Conversation,
  result: &HeadlessTerminalResult,
  exit: Exit,
  since: Option<eukhe_durable::types::EntryId>,
  cx: &Context,
) -> Result<TaskDecision, HeadlessModeError> {
  let activity = activity::run_activity(conversation, since, cx).await?;
  let decide = |report| {
    eukhe_bend::rules::headless::task(exit.cause, activity, report).map_err(HeadlessModeError::Exit)
  };
  let first = decide(Report::Unasked)?;
  let (task, reading) = match first.task {
    Task::Ask => {
      let reading = if let Some(answer) = final_answer(result) {
        read_final_answer(&*final_answer_judge(opened), conversation.id(), &answer, cx).await
      } else {
        AnswerReading::Unjudged("the run left no final answer to read".to_owned())
      };
      let report = match &reading {
        AnswerReading::Done => Report::Done,
        AnswerReading::Left(_) => Report::Left,
        AnswerReading::Unjudged(_) => Report::Unjudged,
      };
      (decide(report)?, Some(reading))
    }
    Task::Stands | Task::Incomplete | Task::Unjudged => (first, None),
  };
  let outcome = match task.task {
    Task::Stands => TaskOutcome::Stands,
    Task::Incomplete => TaskOutcome::Incomplete {
      why: "its final answer states work left",
      remaining: remaining_items(reading.as_ref()),
    },
    Task::Unjudged | Task::Ask => TaskOutcome::Unjudged {
      reason: if let Some(AnswerReading::Unjudged(reason)) = &reading {
        crate::sanitize::text(reason)
      } else {
        String::new()
      },
    },
  };
  Ok(TaskDecision {
    exit: task,
    outcome,
  })
}

fn final_answer(result: &HeadlessTerminalResult) -> Option<Cow<'_, str>> {
  let Some(HeadlessPrimary::Answer(content)) = result.primary.as_ref() else {
    return None;
  };
  let text = content.content_text("");
  (!text.trim().is_empty()).then_some(text)
}

fn final_answer_judge(opened: &HeadlessSession) -> std::sync::Arc<dyn Judge> {
  if let Ok(script) = std::env::var("EUKHE_FAUX_SCRIPT") {
    std::sync::Arc::new(ScriptedJudge::from_script(&script))
  } else {
    session_judge(&opened.session)
  }
}

fn remaining_items(reading: Option<&AnswerReading>) -> Vec<String> {
  if let Some(AnswerReading::Left(items)) = reading {
    items
      .iter()
      .map(|item| crate::sanitize::text(item))
      .collect()
  } else {
    Vec::new()
  }
}

fn remaining_block(remaining: &[String]) -> String {
  match remaining {
    [] => "eukhe: remaining: not listed; see the final answer".to_owned(),
    [item] => format!("eukhe: remaining: {item}"),
    items => format!("eukhe: remaining:\n- {}", items.join("\n- ")),
  }
}

fn incomplete_text(why: &str, remaining: &[String]) -> String {
  format!(
    "eukhe: the task is incomplete: {why}\n{}",
    remaining_block(remaining)
  )
}

fn unjudged_text(reason: &str) -> String {
  format!(
    "eukhe: the final answer could not be judged ({reason}): exit {UNJUDGED_CODE}, the run counts as not done"
  )
}

fn stalled_text(reason: &str) -> String {
  format!("eukhe: the task is incomplete: the autonomous run ended, not done: {reason}")
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum RunStop {
  Ended,
  Parked { until_ms: u64 },
}

fn run_stop(opened: &HeadlessSession, now_ms: u64) -> RunStop {
  match opened
    .session
    .deps()
    .provider_runtime
    .get()
    .and_then(|runtime| runtime.quota_park())
  {
    Some(park) if park.resume_at_ms > now_ms => RunStop::Parked {
      until_ms: park.resume_at_ms,
    },
    Some(_) | None => RunStop::Ended,
  }
}

fn unanswered_line(stop: &RunStop, detail: Option<&str>) -> Option<String> {
  match stop {
    RunStop::Ended => {
      detail.map(|detail| format!("eukhe: the run ended without an answer: {detail}"))
    }
    RunStop::Parked { until_ms } => {
      let reason = detail.map_or_default(|detail| format!(": {detail}"));
      Some(format!(
        "eukhe: the provider's usage limit holds until {}, past the run's wait limit, and parked the session{reason}",
        eukhe_daemon::util::iso_from_unix_ms(*until_ms)
      ))
    }
  }
}

const BUDGET_LIMITED: &str = "budget-limited";

fn watch_reports<T: Clone + Send + 'static>(
  mut reports: tokio::sync::broadcast::Receiver<T>,
  print: impl Fn(T) + Send + 'static,
) {
  use tokio::sync::broadcast::error::RecvError;
  tokio::spawn(async move {
    loop {
      match reports.recv().await {
        Ok(report) => print(report),
        Err(RecvError::Lagged(_)) => {}
        Err(RecvError::Closed) => return,
      }
    }
  });
}

async fn drive_prompts(
  opened: &HeadlessSession,
  conversation: &Conversation,
  watch: &RunWatch,
  options: &RunOptions,
  cx: &Context,
) -> Result<PromptsEnd, HeadlessModeError> {
  let session = &opened.session;
  let harness = session.harness();
  let config = &options.config;
  let quiescent = || wait_quiescent(opened, watch, config.wait_limit, cx);
  let mut run = HeadlessPrompts::start(session, prompts(options)).await?;
  watch_reports(session.budget().plan_notices(), |notice| {
    eprintln!(
      "{}",
      eukhe_daemon::limits_text::plan_usage_line(
        &notice.window,
        notice.reserve_percent,
        eukhe_tui::budget_text::now_ms(),
        &eukhe_daemon::limits_text::local_clock,
      )
    );
  });
  let json_mode = options.app_mode == AppMode::Json;
  watch_reports(session.checks(), move |check| {
    let text = check.text();
    eprintln!("{text}");
    if json_mode {
      print_event(&SessionEvent::CheckUpdate { check, text });
    }
  });
  if let Some(autonomous) = &config.autonomous {
    configure_autonomous(
      harness,
      &session.budget(),
      conversation.id(),
      autonomous_runtime_config(autonomous),
      &opened.cwd,
      cx,
    )
    .await?;
  }
  if let Some(acceptance) = &config.acceptance {
    seed_acceptance(harness, conversation.id(), acceptance, &opened.cwd, cx).await?;
  }
  while let Some(step) = run.next(cx).await {
    match step {
      Ok(()) => {}
      Err(HeadlessError::Command(error)) => return Ok(PromptsEnd::CommandFailed(error)),
      Err(error) => return Err(error.into()),
    }
    if let Settled::GaveUp {
      work,
      limit,
      busy,
      unknown,
    } = quiescent().await?
    {
      return Ok(PromptsEnd::GaveUp {
        work,
        limit,
        busy,
        unknown,
      });
    }
  }
  Ok(PromptsEnd::Completed)
}

fn header_for(
  session_id: &str,
  cwd: &std::path::Path,
  parent_session: Option<&std::path::Path>,
  notice: Option<&crate::headless_session::ResumeNotice>,
) -> serde_json::Value {
  let mut header = serde_json::Map::new();
  header.insert("type".into(), "session".into());
  header.insert("version".into(), 3.into());
  header.insert("id".into(), session_id.into());
  header.insert("timestamp".into(), crate::util_time::now_iso8601().into());
  header.insert("cwd".into(), cwd.display().to_string().into());
  if let Some(parent) = parent_session {
    header.insert("parentSession".into(), parent.display().to_string().into());
  }
  header.insert("rlmDepth".into(), 0.into());
  if let Some(notice) = notice {
    header.insert("notice".into(), notice.to_string().into());
  }
  serde_json::Value::Object(header)
}

struct RunEvents {
  stream: AgentEventStream,
  printer: Arc<Mutex<(EventTranslator, EventSink)>>,
}

enum EventSink {
  Json,
  Progress(Box<PrintTrace>),
}

impl EventSink {
  fn print(&mut self, event: &SessionEvent) {
    match self {
      Self::Json => print_event(event),
      Self::Progress(trace) => {
        for line in trace.push(event) {
          eprintln!("{line}");
        }
      }
    }
  }

  fn finish(&mut self) {
    if let Self::Progress(trace) = self {
      for line in trace.finish() {
        eprintln!("{line}");
      }
    }
  }
}

impl RunEvents {
  async fn start(
    opened: &HeadlessSession,
    conversation: &Conversation,
    json_mode: bool,
    cx: &Context,
  ) -> Result<Option<Self>, SessionError> {
    let sink = if json_mode {
      let header = header_for(
        &opened.session_id,
        &opened.cwd,
        opened.parent_session.as_deref(),
        opened.notice.as_ref(),
      );
      println!("{header}");
      EventSink::Json
    } else if std::io::stderr().is_terminal() {
      EventSink::Progress(Box::new(PrintTrace::for_terminal()))
    } else {
      return Ok(None);
    };
    let stream = opened.session.watch_events(conversation, cx).await?;
    let printer = Arc::new(Mutex::new((
      EventTranslator::new(stream.snapshot(), CoalesceMode::Immediate),
      sink,
    )));
    let listener_printer = Arc::clone(&printer);
    stream.start(Arc::new(move |batch, _cx| {
      let mut printer = listener_printer
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
      let (translator, sink) = &mut *printer;
      for frame in &translator.translate_batch(&batch) {
        sink.print(frame);
      }
      futures::future::ready(Ok(())).boxed()
    }))?;
    Ok(Some(Self { stream, printer }))
  }

  async fn finish(self) {
    self.stream.delivered().await;
    self.stream.stop().await;
    let mut printer = self.printer.lock().unwrap_or_else(PoisonError::into_inner);
    let (translator, sink) = &mut *printer;
    if let Some(frame) = translator.flush() {
      sink.print(&frame);
    }
    sink.finish();
  }
}

fn print_event(event: &SessionEvent) {
  print_event_line(json_line(event));
}

fn print_event_line(line: serde_json::Result<impl std::fmt::Display>) {
  line.map_or_else(
    |error| eprintln!("a session event does not serialize: {error}"),
    |line| println!("{line}"),
  );
}

fn json_line(event: &SessionEvent) -> serde_json::Result<String> {
  if let SessionEvent::MessageUpdate {
    assistant_message_event: update,
    ..
  } = event
  {
    if !matches!(update, StreamUpdate::Message) {
      return serde_json::to_string(&UpdateLine {
        assistant_message_event: update,
      });
    }
  }
  serde_json::to_string(event)
}

#[derive(serde::Serialize)]
#[serde(tag = "type", rename = "message_update", rename_all = "camelCase")]
struct UpdateLine<'a> {
  assistant_message_event: &'a StreamUpdate,
}

mod activity;
mod scripted_judge;
#[cfg(test)]
mod tests;
