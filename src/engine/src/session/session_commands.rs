use std::future::Future;

use eukhe_chord::context::Context;
use eukhe_chord::json::JsonError;
use eukhe_durable::harness::types::CompactionResult;
use eukhe_durable::harness::Conversation;
use eukhe_durable::session::SessionError;
use eukhe_durable::types::TaskId;
use eukhe_types::pi_ai::UserContent;
use eukhe_types::slash_commands::SlashCommandRegistry;
use serde_json::{json, Value};

use crate::acceptance::{
  acceptance_state, bend_check, format_acceptance_status, parse_accept_command, set_acceptance,
  AcceptCommand, ACCEPT_USAGE,
};
use crate::execution::autoresearch::AutoresearchCommandError;
use crate::execution::rlm::{refine_now, RefineRequest};
use crate::orchestration::autonomous::config::{
  now_millis, AgentAutonomousConfig, AgentAutonomousStatus, AUTONOMOUS_STATUS_CUSTOM_TYPE,
};
use crate::orchestration::autonomous::{
  autonomous_state, budget_report, set_autonomous, AutonomousChange,
};
use crate::orchestration::children::worker_session_command;
use crate::orchestration::directors::{push_director, DirectorLimits, Layer};
use crate::orchestration::workflow::command::{
  parse_dynamic_workflow_args, DynamicWorkflowArgsError,
};
use crate::orchestration::workflow::swarm;
use crate::session::context::messages::{
  SESSION_SLASH_COMMAND_CUSTOM_TYPE, SESSION_SLASH_COMMAND_RESULT_CUSTOM_TYPE,
};
use crate::session::deps::SessionShape;
use crate::session::slash_command_args::{
  format_autonomous_status, goal_pointer, parse_auto_command, AutonomousCommand, SlashArgsRefusal,
};
use crate::session::EukheSession;
use crate::storage::entries::custom_entry_draft;
use eukhe_bend::rules::slash_args::AutoName;
use eukhe_durable::harness::types::{InputSubmissionDraft, WhenBusy};
use eukhe_types::acceptance::{owner_checks, AcceptanceState, CheckSpec};
use eukhe_types::input_origin::InputOrigin;
use eukhe_types::workflow::WorkflowSize;

#[cfg(test)]
mod tests;

#[derive(Debug, thiserror::Error)]
pub enum SessionCommandError {
  #[error("Usage: /refine rollback <refinement-id>")]
  RefineUsage,
  #[error("Usage: /remind <text>")]
  RemindUsage,
  #[error("Usage: /force <tool> [--tries <n>]")]
  ForceUsage,
  #[error("{ACCEPT_USAGE}")]
  AcceptUsage,
  #[error("{0}")]
  Accept(String),
  #[error(transparent)]
  SlashArgs(#[from] SlashArgsRefusal),
  #[error(transparent)]
  DynamicWorkflowArgs(#[from] DynamicWorkflowArgsError),
  #[error("{0:#}")]
  Refine(#[source] anyhow::Error),
  #[error("{0:#}")]
  Rules(#[source] anyhow::Error),
  #[error(transparent)]
  Loop(#[from] crate::orchestration::loop_mode::LoopCommandError),
  #[error(transparent)]
  Autoresearch(#[from] AutoresearchCommandError),
  #[error("No worker yet: /{name} applies to the worker, which main creates with the first work you give it")]
  NoWorker { name: String },
  #[error("{0:#}")]
  Worker(#[source] anyhow::Error),
  #[error(transparent)]
  Row(#[from] JsonError),
  #[error(transparent)]
  Status(#[from] serde_json::Error),
  #[error(transparent)]
  Session(#[from] SessionError),
  #[error("{commit}")]
  Unrecorded {
    failure: Box<SessionCommandError>,
    #[source]
    commit: Box<SessionCommandError>,
  },
}

#[derive(Debug, Default, PartialEq)]
pub(crate) struct RefineCommandOptions {
  pub(crate) instructions: Option<String>,
  pub(crate) rollback_id: Option<String>,
  pub(crate) global: bool,
}

/// # Errors
pub(crate) fn parse_refine_command_options(
  args: &str,
) -> Result<RefineCommandOptions, SessionCommandError> {
  let mut rest = args.trim();
  let mut global = false;
  if rest.starts_with("--global") && matches!(rest.as_bytes().get(8), None | Some(b' ' | b'\t')) {
    global = true;
    rest = rest["--global".len()..].trim();
  }
  if rest == "rollback" {
    return Err(SessionCommandError::RefineUsage);
  }
  if rest
    .strip_prefix("rollback")
    .is_some_and(|tail| tail.starts_with([' ', '\t']))
  {
    let mut rollback_id = rest["rollback".len()..].trim().to_string();
    if rollback_id == "--global" {
      return Err(SessionCommandError::RefineUsage);
    }
    if rollback_id.ends_with(" --global") {
      global = true;
      rollback_id = rollback_id.trim_end_matches(" --global").trim().to_string();
    }
    if rollback_id.is_empty() {
      return Err(SessionCommandError::RefineUsage);
    }
    return Ok(RefineCommandOptions {
      instructions: None,
      rollback_id: Some(rollback_id),
      global,
    });
  }
  Ok(RefineCommandOptions {
    instructions: (!rest.is_empty()).then(|| rest.to_string()),
    rollback_id: None,
    global,
  })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionCommandName {
  Compact,
  Refine,
  Rules,
  Auto(AutoName),
  Accept,
  Remind,
  Force,
  DynamicWorkflow,
  Swarm,
  Autoresearch,
  Loop,
}

impl SessionCommandName {
  #[must_use]
  pub fn as_str(self) -> &'static str {
    match self {
      Self::Compact => "compact",
      Self::Refine => "refine",
      Self::Rules => "rules",
      Self::Auto(_) => "auto",
      Self::Accept => "accept",
      Self::Remind => "remind",
      Self::Force => "force",
      Self::DynamicWorkflow => "workflow",
      Self::Swarm => "swarm",
      Self::Autoresearch => "autoresearch",
      Self::Loop => "loop",
    }
  }

  #[must_use]
  pub fn from_name(name: &str) -> Option<Self> {
    Some(match name {
      "compact" => Self::Compact,
      "refine" => Self::Refine,
      "rules" => Self::Rules,
      "auto" => Self::Auto(AutoName::Auto),
      "autonomous" => Self::Auto(AutoName::Autonomous),
      "accept" => Self::Accept,
      "remind" => Self::Remind,
      "force" => Self::Force,
      "workflow" => Self::DynamicWorkflow,
      "swarm" => Self::Swarm,
      "autoresearch" => Self::Autoresearch,
      "loop" => Self::Loop,
      _ => return None,
    })
  }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionCommand {
  pub name: SessionCommandName,
  pub args: String,
  pub text: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RemovedCommandName {
  Goal,
}

impl RemovedCommandName {
  fn as_str(self) -> &'static str {
    match self {
      Self::Goal => "goal",
    }
  }

  fn pointer(self, args: &str) -> String {
    match self {
      Self::Goal => goal_pointer(args),
    }
  }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemovedCommand {
  name: RemovedCommandName,
  args: String,
  text: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PromptCommand {
  Session(SessionCommand),
  Removed(RemovedCommand),
}

#[derive(Debug, Default)]
pub struct SessionCommandOutcome {
  pub rule_result: Option<String>,
  pub error: Option<SessionCommandError>,
  pub compaction: Option<TaskId<CompactionResult>>,
  pub acceptance: Option<AcceptanceState>,
  pub autonomous: Option<AgentAutonomousStatus>,
  pub dynamic_workflow: Option<WorkflowSize>,
}

impl SessionCommandOutcome {
  #[must_use]
  pub fn refinement_failed(&self) -> Option<&SessionCommandError> {
    let failure = match self.error.as_ref()? {
      SessionCommandError::Unrecorded { failure, .. } => &**failure,
      error => error,
    };
    matches!(failure, SessionCommandError::Refine(_)).then_some(failure)
  }
}

#[must_use]
pub fn classify_session_command(text: &str) -> Option<SessionCommand> {
  let resolved = SlashCommandRegistry::builtin_cached().parse(text)?;
  let name = SessionCommandName::from_name(&resolved.original_name)
    .or_else(|| SessionCommandName::from_name(resolved.name))?;
  Some(SessionCommand {
    name,
    args: resolved.args,
    text: text.to_owned(),
  })
}

#[must_use]
pub fn classify_removed_command(text: &str) -> Option<RemovedCommand> {
  let (name, args) = eukhe_types::slash_commands::parse_slash_command(text)?;
  let name = match name.as_str() {
    "goal" => RemovedCommandName::Goal,
    _ => return None,
  };
  Some(RemovedCommand {
    name,
    args,
    text: text.to_owned(),
  })
}

#[must_use]
pub fn classify_prompt_command(text: &str) -> Option<PromptCommand> {
  if let Some(command) = classify_removed_command(text) {
    return Some(PromptCommand::Removed(command));
  }
  classify_session_command(text).map(PromptCommand::Session)
}

/// # Errors
pub async fn execute_removed_command(
  conversation: &Conversation,
  command: &RemovedCommand,
  cx: &Context,
) -> Result<(), SessionCommandError> {
  append_row(conversation, echo_row(command), cx).await?;
  show_result(
    conversation,
    command,
    command.name.pointer(&command.args),
    cx,
  )
  .await
}

pub async fn execute_session_command(
  session: &EukheSession,
  conversation: &Conversation,
  command: &SessionCommand,
  cx: &Context,
) -> SessionCommandOutcome {
  let mut outcome = SessionCommandOutcome::default();
  if let Err(error) = append_row(conversation, echo_row(command), cx).await {
    outcome.error = Some(error);
    return outcome;
  }
  let result = match command.name {
    SessionCommandName::Auto(_) | SessionCommandName::Accept | SessionCommandName::Swarm
      if session.deps().shape == SessionShape::Main =>
    {
      execute_on_worker(session, conversation, command, cx).await
    }
    SessionCommandName::Compact => execute_compact(conversation, command, &mut outcome, cx).await,
    SessionCommandName::Refine => execute_refine(session, conversation, command, cx).await,
    SessionCommandName::Rules => {
      match crate::orchestration::stream_rules::generate(
        session.deps(),
        conversation,
        &command.args,
        cx,
      )
      .await
      {
        Ok(text) => {
          outcome.rule_result = Some(text.clone());
          show_result(conversation, command, text, cx).await
        }
        Err(error) => Err(SessionCommandError::Rules(error)),
      }
    }
    SessionCommandName::Auto(name) => {
      execute_auto(session, conversation, command, name, &mut outcome, cx).await
    }
    SessionCommandName::Accept => {
      execute_accept(session, conversation, command, &mut outcome, cx).await
    }
    SessionCommandName::Remind => match command.args.trim() {
      "" => Err(SessionCommandError::RemindUsage),
      text => {
        let layer = Layer::reminder(text.to_owned());
        let report = "Reminder added: it leads the next continuation.".to_owned();
        push_layer(session, conversation, command, layer, report, cx).await
      }
    },
    SessionCommandName::Force => match parse_force_command(&command.args) {
      Ok((tool, tries)) => {
        let report = format!("The next requests force a call to `{tool}`.");
        let layer = Layer::force_tool(tool, tries);
        push_layer(session, conversation, command, layer, report, cx).await
      }
      Err(usage) => Err(usage),
    },
    SessionCommandName::DynamicWorkflow => {
      execute_dynamic_workflow(session, conversation, command, &mut outcome, cx).await
    }
    SessionCommandName::Swarm => {
      show_text_result(
        conversation,
        command,
        swarm::command(session.deps(), conversation, &command.args, cx),
        cx,
      )
      .await
    }
    SessionCommandName::Loop => {
      show_text_result(
        conversation,
        command,
        crate::orchestration::loop_mode::execute_loop_command(
          session.deps(),
          conversation,
          &command.args,
          cx,
        ),
        cx,
      )
      .await
    }
    SessionCommandName::Autoresearch => {
      show_text_result(
        conversation,
        command,
        crate::execution::autoresearch::execute_command(session, conversation, &command.args, cx),
        cx,
      )
      .await
    }
  };
  if let Err(failure) = result {
    let committed = append_row(conversation, failure_row(command, &failure.to_string()), cx).await;
    outcome.error = Some(match committed {
      Ok(()) => failure,
      Err(commit) => SessionCommandError::Unrecorded {
        failure: Box::new(failure),
        commit: Box::new(commit),
      },
    });
  }
  outcome
}

/// # Errors
pub async fn commit_session_command_echo(
  conversation: &Conversation,
  command: &SessionCommand,
  cx: &Context,
) -> Result<(), SessionCommandError> {
  append_row(conversation, echo_row(command), cx).await
}

/// # Errors
pub async fn commit_session_command_failure(
  conversation: &Conversation,
  command: &SessionCommand,
  error: &str,
  cx: &Context,
) -> Result<(), SessionCommandError> {
  append_row(conversation, failure_row(command, error), cx).await
}

struct Row {
  custom_type: &'static str,
  text: String,
  display: bool,
  details: Value,
}

trait CommandRowIdentity {
  fn row_name(&self) -> &str;
  fn row_args(&self) -> &str;
  fn row_text(&self) -> &str;
}

impl CommandRowIdentity for SessionCommand {
  fn row_name(&self) -> &str {
    self.name.as_str()
  }

  fn row_args(&self) -> &str {
    &self.args
  }

  fn row_text(&self) -> &str {
    &self.text
  }
}

impl CommandRowIdentity for RemovedCommand {
  fn row_name(&self) -> &str {
    self.name.as_str()
  }

  fn row_args(&self) -> &str {
    &self.args
  }

  fn row_text(&self) -> &str {
    &self.text
  }
}

fn command_details(command: &impl CommandRowIdentity) -> Value {
  json!({
      "command": {
          "name": command.row_name(),
          "args": command.row_args(),
          "text": command.row_text(),
      }
  })
}

fn echo_row(command: &impl CommandRowIdentity) -> Row {
  Row {
    custom_type: SESSION_SLASH_COMMAND_CUSTOM_TYPE,
    text: command.row_text().to_owned(),
    display: true,
    details: command_details(command),
  }
}

#[derive(Clone, Copy)]
enum Visibility {
  Shown,
  Hidden,
}

fn result_row(command: &impl CommandRowIdentity, text: String, visibility: Visibility) -> Row {
  let mut details = command_details(command);
  details["success"] = json!(true);
  details["severity"] = json!("info");
  Row {
    custom_type: SESSION_SLASH_COMMAND_RESULT_CUSTOM_TYPE,
    text,
    display: matches!(visibility, Visibility::Shown),
    details,
  }
}

fn failure_row(command: &impl CommandRowIdentity, error: &str) -> Row {
  let mut details = command_details(command);
  details["success"] = json!(false);
  details["severity"] = json!("error");
  details["error"] = json!(error);
  Row {
    custom_type: SESSION_SLASH_COMMAND_RESULT_CUSTOM_TYPE,
    text: format!("Command failed: {error}"),
    display: true,
    details,
  }
}

async fn show_result(
  conversation: &Conversation,
  command: &impl CommandRowIdentity,
  text: String,
  cx: &Context,
) -> Result<(), SessionCommandError> {
  append_row(
    conversation,
    result_row(command, text, Visibility::Shown),
    cx,
  )
  .await
}

async fn show_text_result<E>(
  conversation: &Conversation,
  command: &SessionCommand,
  run: impl Future<Output = Result<String, E>>,
  cx: &Context,
) -> Result<(), SessionCommandError>
where
  E: Into<SessionCommandError>,
{
  match run.await {
    Ok(text) => show_result(conversation, command, text, cx).await,
    Err(error) => Err(error.into()),
  }
}

async fn append_row(
  conversation: &Conversation,
  row: Row,
  cx: &Context,
) -> Result<(), SessionCommandError> {
  let draft = custom_entry_draft(
    row.custom_type,
    UserContent::Text(row.text),
    row.display,
    Some(row.details),
    now_millis(),
  )?;
  let conversation_id = conversation.id();
  conversation
    .commit(
      move |tx| async move {
        tx.append_entry(conversation_id, draft).await?;
        Ok(())
      },
      cx,
    )
    .await?;
  Ok(())
}

async fn execute_on_worker(
  session: &EukheSession,
  conversation: &Conversation,
  command: &SessionCommand,
  cx: &Context,
) -> Result<(), SessionCommandError> {
  let name = command.name.as_str();
  let no_worker = || SessionCommandError::NoWorker {
    name: name.to_owned(),
  };
  let Some(host) = session.deps().children.as_ref() else {
    return Err(no_worker());
  };
  match worker_session_command(
    session.harness(),
    host.as_ref(),
    conversation.id(),
    &command.text,
    cx,
  )
  .await
  {
    Ok(Some(worker)) => {
      let text = format!("/{name} applied to {worker}: its chat shows the result.");
      show_result(conversation, command, text, cx).await
    }
    Ok(None) => Err(no_worker()),
    Err(error) => Err(SessionCommandError::Worker(error)),
  }
}

async fn execute_compact(
  conversation: &Conversation,
  command: &SessionCommand,
  outcome: &mut SessionCommandOutcome,
  cx: &Context,
) -> Result<(), SessionCommandError> {
  let instructions = (!command.args.is_empty()).then(|| command.args.clone());
  let task = conversation.compact(instructions, cx).await?;
  outcome.compaction = Some(task);
  Ok(())
}

async fn execute_refine(
  session: &EukheSession,
  conversation: &Conversation,
  command: &SessionCommand,
  cx: &Context,
) -> Result<(), SessionCommandError> {
  let options = parse_refine_command_options(&command.args)?;
  let request = RefineRequest {
    instructions: options.instructions,
    global: options.global,
    rollback_id: options.rollback_id,
  };
  let result = refine_now(session.deps(), conversation, request, cx)
    .await
    .map_err(SessionCommandError::Refine)?;
  let applied = result
    .applied_edits
    .iter()
    .filter(|edit| edit.applied)
    .count();
  let text = format!(
    "Refined continual harness state: {applied} edit{} applied.",
    if applied == 1 { "" } else { "s" }
  );
  append_row(
    conversation,
    result_row(command, text, Visibility::Hidden),
    cx,
  )
  .await
}

fn is_intent(spec: &CheckSpec) -> bool {
  matches!(spec, CheckSpec::Intent { .. })
}

fn without_intent(checks: Vec<CheckSpec>) -> Vec<CheckSpec> {
  checks.into_iter().filter(|spec| !is_intent(spec)).collect()
}

async fn execute_accept(
  session: &EukheSession,
  conversation: &Conversation,
  command: &SessionCommand,
  outcome: &mut SessionCommandOutcome,
  cx: &Context,
) -> Result<(), SessionCommandError> {
  let Some(asked) = parse_accept_command(&command.args) else {
    return Err(::core::convert::Into::into(
      SessionCommandError::AcceptUsage,
    ));
  };
  let harness = session.harness();
  let id = conversation.id();
  let cwd = &session.deps().cwd;
  let current = acceptance_state(harness, id, cx).await?;
  let specs = |state: &AcceptanceState| -> Vec<CheckSpec> {
    state
      .checks
      .iter()
      .map(|check| check.spec.clone())
      .collect()
  };
  let state = match asked {
    AcceptCommand::Status => current,
    AcceptCommand::Clear => set_acceptance(harness, id, Vec::new(), None, cwd, cx).await?,
    AcceptCommand::Returns(max_returns) => {
      set_acceptance(harness, id, specs(&current), Some(max_returns), cwd, cx).await?
    }
    AcceptCommand::Add(check) => {
      set_acceptance(
        harness,
        id,
        with_check(specs(&current), check),
        None,
        cwd,
        cx,
      )
      .await?
    }
    AcceptCommand::Bend { entry, strength } => {
      let check =
        bend_check(cwd, entry.as_deref(), strength).map_err(SessionCommandError::Accept)?;
      set_acceptance(
        harness,
        id,
        with_check(specs(&current), check),
        None,
        cwd,
        cx,
      )
      .await?
    }
    AcceptCommand::Intent(on) => {
      let checks = without_intent(specs(&current));
      set_acceptance(harness, id, owner_checks(checks, on), None, cwd, cx).await?
    }
  };
  let text = format_acceptance_status(&state)?;
  outcome.acceptance = Some(state);
  show_result(conversation, command, text, cx).await
}

fn with_check(all: Vec<CheckSpec>, check: CheckSpec) -> Vec<CheckSpec> {
  let intent = all.is_empty() || all.iter().any(is_intent);
  let mut checks = without_intent(all);
  checks.push(check);
  owner_checks(checks, intent)
}

async fn execute_auto(
  session: &EukheSession,
  conversation: &Conversation,
  command: &SessionCommand,
  name: AutoName,
  outcome: &mut SessionCommandOutcome,
  cx: &Context,
) -> Result<(), SessionCommandError> {
  let parsed = parse_auto_command(name, &command.args)?;
  let harness = session.harness();
  let budget = session.budget();
  let id = conversation.id();
  let cwd = &session.deps().cwd;
  match parsed {
    AutonomousCommand::On { config } => {
      let status =
        set_autonomous(harness, &budget, id, AutonomousChange::On(config), cwd, cx).await?;
      outcome.autonomous = Some(status);
      Ok(())
    }
    AutonomousCommand::Off => {
      let status = set_autonomous(harness, &budget, id, AutonomousChange::Off, cwd, cx).await?;
      outcome.autonomous = Some(status);
      Ok(())
    }
    AutonomousCommand::Task { text } => {
      let config = AgentAutonomousConfig::default();
      let status =
        set_autonomous(harness, &budget, id, AutonomousChange::On(config), cwd, cx).await?;
      outcome.autonomous = Some(status);
      conversation
        .submit(
          InputSubmissionDraft {
            request_id: None,
            content: UserContent::Text(text),
            when_busy: Some(WhenBusy::FollowUp),
            origin: InputOrigin::User,
            entry: None,
          },
          cx,
        )
        .await?;
      Ok(())
    }
    AutonomousCommand::Status => {
      let report = budget_report(&budget).await?;
      let status = autonomous_state(harness, id, cx).await?.status(report);
      let details = serde_json::to_value(&status)?;
      let row = Row {
        custom_type: AUTONOMOUS_STATUS_CUSTOM_TYPE,
        text: format_autonomous_status(&status),
        display: true,
        details,
      };
      outcome.autonomous = Some(status);
      append_row(conversation, row, cx).await
    }
  }
}

/// # Errors
fn parse_force_command(args: &str) -> Result<(String, u32), SessionCommandError> {
  let mut words = args.split_whitespace();
  let Some(tool) = words.next().filter(|tool| !tool.starts_with("--")) else {
    return Err(SessionCommandError::ForceUsage);
  };
  let tries = match (words.next(), words.next(), words.next()) {
    (None, None, None) => 1,
    (Some("--tries"), Some(tries), None) => {
      tries.parse().map_err(|_| SessionCommandError::ForceUsage)?
    }
    _ => return Err(SessionCommandError::ForceUsage),
  };
  Ok((tool.to_owned(), tries))
}

async fn execute_dynamic_workflow(
  session: &EukheSession,
  conversation: &Conversation,
  command: &SessionCommand,
  outcome: &mut SessionCommandOutcome,
  cx: &Context,
) -> Result<(), SessionCommandError> {
  let parsed = parse_dynamic_workflow_args(&command.args)?;
  let mode = swarm::state(session.harness(), conversation.id(), cx).await?;
  let manager = session.deps().settings.manager();
  let size = parsed
    .size
    .unwrap_or_else(|| mode.default_size(manager.get_workflow_size()));
  let limits = mode.limits(size, manager.get_subagent_max_concurrency());
  let request_json = serde_json::Value::String(parsed.request.clone());
  let text = format!(
        "Run this request as a dynamic workflow: author one orchestration script and run it with one `workflow` tool call, with `size: \"{size}\"` and `args: {request_json}`. Size {size}: at most {concurrency} agents at once; additional work queues for a slot. Run budgets bound spending. Give each agent a short `label`, use `meta.phases` and `phase()` for the stages. The run goes on in the background: tell me it started, then end your turn; when its result message arrives, summarize the result for me.\n\nRequest: {request}",
        size = size.as_str(),
        concurrency = limits.concurrency,
        request = parsed.request,
    );
  conversation
    .submit(
      InputSubmissionDraft {
        request_id: None,
        content: UserContent::Text(text),
        when_busy: Some(WhenBusy::FollowUp),
        origin: InputOrigin::User,
        entry: None,
      },
      cx,
    )
    .await?;
  outcome.dynamic_workflow = Some(size);
  Ok(())
}

#[tracing::instrument(skip_all)]
async fn push_layer(
  session: &EukheSession,
  conversation: &Conversation,
  command: &SessionCommand,
  layer: Layer,
  text: String,
  cx: &Context,
) -> Result<(), SessionCommandError> {
  let limits = DirectorLimits::of(session.deps().settings.manager().settings());
  push_director(session.harness(), conversation.id(), layer, limits, cx).await?;
  show_result(conversation, command, text, cx).await
}
