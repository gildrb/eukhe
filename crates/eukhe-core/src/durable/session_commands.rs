//! Session slash commands on the durable session: `/compact`, `/refine`, `/rules`,
//! `/auto` (typed also as `/autonomous`), `/accept`, `/remind`, `/force`,
//! `/dynamic-workflow`, `/autoresearch`, and `/loop`, including the
//! `/refine` and `/force` argument parsing; the removed `/goal` answers
//! only its pointer to `/auto`.
//! Shared by print mode, rpc mode, and the daemon worker's prompt path.
//! On main (`sessionShape` `main-worker`) `/auto` and `/accept` run on its
//! worker, where the work runs.
//!
//! The rows are `eukhe.custom` entries committed on the command's
//! conversation: the `session_slash_command` echo first (durable whether the
//! command succeeds or fails), then the command's own rows and its
//! `session_slash_command_result` row. A failure appends the
//! `Command failed: <e>` result row and reports the raw error.

use eukhe_chord::context::Context;
use eukhe_chord::json::JsonError;
use eukhe_durable::harness::types::CompactionResult;
use eukhe_durable::harness::Conversation;
use eukhe_durable::session::SessionError;
use eukhe_durable::types::{EntryDraft, TaskId};
use eukhe_types::pi_ai::UserContent;
use eukhe_types::slash_commands::SlashCommandRegistry;
use serde_json::{json, Value};

use super::acceptance::{
    acceptance_state, bend_check, format_acceptance_status, parse_accept_command, set_acceptance,
    AcceptCommand, ACCEPT_USAGE,
};
use super::autonomous::{autonomous_state, budget_report, set_autonomous, AutonomousChange};
use super::children::worker_session_command;
use super::deps::SessionShape;
use super::directors::{push_director, DirectorLimits, Layer};
use super::entries::custom_entry_draft;
use super::messages::{
    SESSION_SLASH_COMMAND_CUSTOM_TYPE, SESSION_SLASH_COMMAND_RESULT_CUSTOM_TYPE,
};
use super::rlm::{refine_now, RefineRequest};
use super::workflow::command::{parse_dynamic_workflow_args, DynamicWorkflowArgsError};
use super::workflow::effective_limits;
use super::EukheSession;
use crate::autonomous::{
    now_millis, AgentAutonomousConfig, AgentAutonomousStatus, AUTONOMOUS_STATUS_CUSTOM_TYPE,
};
use crate::autoresearch::AutoresearchCommandError;
use crate::slash_command_args::{
    format_autonomous_status, goal_pointer, parse_auto_command, AutonomousCommand, SlashArgsRefusal,
};
use eukhe_bend::rules::slash_args::AutoName;
use eukhe_durable::harness::types::{InputSubmissionDraft, WhenBusy};
use eukhe_types::acceptance::{owner_checks, AcceptanceState, CheckSpec};
use eukhe_types::input_origin::InputOrigin;
use eukhe_types::workflow::WorkflowSize;

#[cfg(test)]
mod tests;

/// Why a session command failed. `Display` is the raw failure: the `<e>`
/// of its `Command failed: <e>` row.
#[derive(Debug, thiserror::Error)]
pub enum SessionCommandError {
    /// `/refine rollback` without a refinement id.
    #[error("Usage: /refine rollback <refinement-id>")]
    RefineUsage,
    /// `/remind` without text.
    #[error("Usage: /remind <text>")]
    RemindUsage,
    /// `/force` without a tool, or a `--tries` that is no count.
    #[error("Usage: /force <tool> [--tries <n>]")]
    ForceUsage,
    /// `/accept` arguments that name no check.
    #[error("{ACCEPT_USAGE}")]
    AcceptUsage,
    /// `/accept` named a check the workspace cannot carry (`/accept bend`
    /// with no entry or no law).
    #[error("{0}")]
    Accept(String),
    /// The compiled core refused `/auto` arguments.
    #[error(transparent)]
    SlashArgs(#[from] SlashArgsRefusal),
    /// `/dynamic-workflow` arguments did not parse.
    #[error(transparent)]
    DynamicWorkflowArgs(#[from] DynamicWorkflowArgsError),
    /// The `/refine` run failed (TS `refine_failed`).
    #[error("{0:#}")]
    Refine(#[source] anyhow::Error),
    /// `/rules` could not generate, validate or save the rule.
    #[error("{0:#}")]
    Rules(#[source] anyhow::Error),
    /// `/loop` arguments did not parse, or the loop's step failed.
    #[error(transparent)]
    Loop(#[from] super::loop_mode::LoopCommandError),
    /// `/autoresearch` failed.
    #[error(transparent)]
    Autoresearch(#[from] AutoresearchCommandError),
    /// `/auto` or `/accept` on main before main created its worker.
    #[error("No worker yet: /{name} applies to the worker, which main creates with the first work you give it")]
    NoWorker { name: String },
    /// Main could not hand the command to its worker.
    #[error("{0:#}")]
    Worker(#[source] anyhow::Error),
    /// A command row is not strict JSON.
    #[error(transparent)]
    Row(#[from] JsonError),
    /// The autonomous status did not serialize.
    #[error(transparent)]
    Status(#[from] serde_json::Error),
    /// The session failed to read or commit.
    #[error(transparent)]
    Session(#[from] SessionError),
    /// The command failed with `failure`, and its `Command failed` row
    /// then failed to commit with `commit`; the reported text is the
    /// commit's.
    #[error("{commit}")]
    Unrecorded {
        failure: Box<SessionCommandError>,
        #[source]
        commit: Box<SessionCommandError>,
    },
}

/// Parsed `/refine` options.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct RefineCommandOptions {
    pub(crate) instructions: Option<String>,
    pub(crate) rollback_id: Option<String>,
    pub(crate) global: bool,
}

/// Parse `/refine [--global] [instructions]` and `/refine rollback <id>`.
///
/// # Errors
///
/// [`SessionCommandError::RefineUsage`] when `rollback` is given without a
/// refinement id.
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
    if let Some(tail) = rest.strip_prefix("rollback") {
        if tail.starts_with('\t') || tail.starts_with(' ') {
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
    }
    Ok(RefineCommandOptions {
        instructions: (!rest.is_empty()).then(|| rest.to_string()),
        rollback_id: None,
        global,
    })
}

/// The session-executed commands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionCommandName {
    Compact,
    Refine,
    Rules,
    /// `/auto`, and the name it was typed as.
    Auto(AutoName),
    /// The removed `/goal`: it answers only its pointer to `/auto`.
    Goal,
    Accept,
    Remind,
    Force,
    DynamicWorkflow,
    Autoresearch,
    Loop,
}

impl SessionCommandName {
    /// The command's name (`compact`, `refine`, `rules`, `auto`, `goal`, `accept`,
    /// `remind`, `force`, `dynamic-workflow`, `autoresearch`, `loop`).
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Compact => "compact",
            Self::Refine => "refine",
            Self::Rules => "rules",
            Self::Auto(_) => "auto",
            Self::Goal => "goal",
            Self::Accept => "accept",
            Self::Remind => "remind",
            Self::Force => "force",
            Self::DynamicWorkflow => "dynamic-workflow",
            Self::Autoresearch => "autoresearch",
            Self::Loop => "loop",
        }
    }

    /// The session command typed as `name` (`/auto`'s alias `autonomous`
    /// and the removed `goal` included); `None` for any other name.
    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "compact" => Some(Self::Compact),
            "refine" => Some(Self::Refine),
            "rules" => Some(Self::Rules),
            "auto" => Some(Self::Auto(AutoName::Auto)),
            "autonomous" => Some(Self::Auto(AutoName::Autonomous)),
            "goal" => Some(Self::Goal),
            "accept" => Some(Self::Accept),
            "remind" => Some(Self::Remind),
            "force" => Some(Self::Force),
            "dynamic-workflow" => Some(Self::DynamicWorkflow),
            "autoresearch" => Some(Self::Autoresearch),
            "loop" => Some(Self::Loop),
            _ => None,
        }
    }
}

/// A parsed session slash command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionCommand {
    pub name: SessionCommandName,
    /// The arguments after the command name.
    pub args: String,
    /// The input as typed.
    pub text: String,
}

/// What one execution produced.
#[derive(Debug, Default)]
pub struct SessionCommandOutcome {
    /// `/rules`: the saved rule or the unsaved candidate and validation result.
    pub rule_result: Option<String>,
    /// The raw failure (the `Command failed: ...` row is already committed).
    pub error: Option<SessionCommandError>,
    /// `/compact`: the admitted compaction task (it emits its own events).
    pub compaction: Option<TaskId<CompactionResult>>,
    /// `/accept`: the resulting acceptance.
    pub acceptance: Option<AcceptanceState>,
    /// `/auto`: the resulting status.
    pub autonomous: Option<AgentAutonomousStatus>,
    /// `/dynamic-workflow`: the size of the workflow it asked for.
    pub dynamic_workflow: Option<WorkflowSize>,
}

impl SessionCommandOutcome {
    /// `/refine`: the refinement run's own failure (TS `refine_failed`);
    /// a usage error never ran a refinement and answers `None`.
    #[must_use]
    pub fn refinement_failed(&self) -> Option<&SessionCommandError> {
        let failure = match self.error.as_ref()? {
            SessionCommandError::Unrecorded { failure, .. } => &**failure,
            error => error,
        };
        matches!(failure, SessionCommandError::Refine(_)).then_some(failure)
    }
}

/// Classify `text` as a session command through the builtin slash-command
/// table (aliases resolve to their command; `/auto` keeps the name it was
/// typed as); `None` for any other input. Prompt templates are the
/// caller's: classify the expanded text.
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

/// Execute `command` on `conversation` of `session`: commit the echo row,
/// run the command, and commit its rows. Failures land in `error` with the
/// `Command failed: <e>` result row committed; a failed echo commit runs
/// nothing.
pub async fn execute_session_command(
    session: &EukheSession,
    conversation: &Conversation,
    command: &SessionCommand,
    cx: &Context,
) -> SessionCommandOutcome {
    let mut outcome = SessionCommandOutcome::default();
    if let Err(error) = append_rows(conversation, vec![echo_row(command)], cx).await {
        outcome.error = Some(error);
        return outcome;
    }
    let result = match command.name {
        // Main's directors drive the work, and the work runs on its worker.
        SessionCommandName::Auto(_) | SessionCommandName::Accept
            if session.deps().shape == SessionShape::Main =>
        {
            execute_on_worker(session, conversation, command, cx).await
        }
        SessionCommandName::Compact => {
            execute_compact(conversation, command, &mut outcome, cx).await
        }
        SessionCommandName::Refine => execute_refine(session, conversation, command, cx).await,
        SessionCommandName::Rules => {
            match super::stream_rules::generate(session.deps(), conversation, &command.args, cx)
                .await
            {
                Ok(text) => {
                    outcome.rule_result = Some(text.clone());
                    append_rows(
                        conversation,
                        vec![result_row(command, text, Visibility::Shown)],
                        cx,
                    )
                    .await
                }
                Err(error) => Err(SessionCommandError::Rules(error)),
            }
        }
        SessionCommandName::Auto(name) => {
            execute_auto(session, conversation, command, name, &mut outcome, cx).await
        }
        SessionCommandName::Goal => {
            let pointer = goal_pointer(&command.args);
            append_rows(
                conversation,
                vec![result_row(command, pointer, Visibility::Shown)],
                cx,
            )
            .await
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
        SessionCommandName::Loop => {
            match super::loop_mode::execute_loop_command(
                session.deps(),
                conversation,
                &command.args,
                cx,
            )
            .await
            {
                Ok(text) => {
                    append_rows(
                        conversation,
                        vec![result_row(command, text, Visibility::Shown)],
                        cx,
                    )
                    .await
                }
                Err(error) => Err(error.into()),
            }
        }
        SessionCommandName::Autoresearch => {
            match crate::autoresearch::execute_command(session, conversation, &command.args, cx)
                .await
            {
                Ok(text) => {
                    append_rows(
                        conversation,
                        vec![result_row(command, text, Visibility::Shown)],
                        cx,
                    )
                    .await
                }
                Err(error) => Err(error.into()),
            }
        }
    };
    if let Err(failure) = result {
        let committed = append_rows(
            conversation,
            vec![failure_row(command, &failure.to_string())],
            cx,
        )
        .await;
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

/// Commit only the `session_slash_command` echo row of `command`: the
/// host that runs the command itself (the daemon worker's `/compact`,
/// which drives the manual compaction and its event pair) records the
/// attempt first, as [`execute_session_command`] does.
///
/// # Errors
///
/// The commit failure.
pub async fn commit_session_command_echo(
    conversation: &Conversation,
    command: &SessionCommand,
    cx: &Context,
) -> Result<(), SessionCommandError> {
    append_rows(conversation, vec![echo_row(command)], cx).await
}

/// Commit the `Command failed: <error>` result row of `command` (the
/// failure arm of a host-run command, see [`commit_session_command_echo`]).
///
/// # Errors
///
/// The commit failure.
pub async fn commit_session_command_failure(
    conversation: &Conversation,
    command: &SessionCommand,
    error: &str,
    cx: &Context,
) -> Result<(), SessionCommandError> {
    append_rows(conversation, vec![failure_row(command, error)], cx).await
}

/// A custom row before its timestamp and draft.
struct Row {
    custom_type: &'static str,
    text: String,
    display: bool,
    details: Value,
}

/// The command description carried by echo and result rows.
fn command_details(command: &SessionCommand) -> Value {
    json!({
        "command": {
            "name": command.name.as_str(),
            "args": command.args,
            "text": command.text,
        }
    })
}

/// The `session_slash_command` echo row.
fn echo_row(command: &SessionCommand) -> Row {
    Row {
        custom_type: SESSION_SLASH_COMMAND_CUSTOM_TYPE,
        text: command.text.clone(),
        display: true,
        details: command_details(command),
    }
}

/// How a result row reads.
#[derive(Clone, Copy)]
enum Visibility {
    Shown,
    Hidden,
}

/// The `session_slash_command_result` row of a success.
fn result_row(command: &SessionCommand, text: String, visibility: Visibility) -> Row {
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

/// The `session_slash_command_result` row of a failure.
fn failure_row(command: &SessionCommand, error: &str) -> Row {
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

/// Commit `rows` in order on `conversation`, in one commit.
async fn append_rows(
    conversation: &Conversation,
    rows: Vec<Row>,
    cx: &Context,
) -> Result<(), SessionCommandError> {
    let timestamp = now_millis();
    let drafts = rows
        .into_iter()
        .map(|row| {
            custom_entry_draft(
                row.custom_type,
                UserContent::Text(row.text),
                row.display,
                Some(row.details),
                timestamp,
            )
        })
        .collect::<Result<Vec<EntryDraft>, _>>()?;
    let conversation_id = conversation.id();
    conversation
        .commit(
            move |tx| async move {
                for draft in drafts {
                    tx.append_entry(conversation_id, draft).await?;
                }
                Ok(())
            },
            cx,
        )
        .await?;
    Ok(())
}

/// `/auto` and `/accept` on main (`sessionShape` `main-worker`): the
/// command runs on main's worker as if typed there (a stopped worker
/// wakes for it); main records where it went. Main without a worker yet
/// refuses: its first hand-over creates the worker.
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
            append_rows(
                conversation,
                vec![result_row(command, text, Visibility::Shown)],
                cx,
            )
            .await
        }
        Ok(None) => Err(no_worker()),
        Err(error) => Err(SessionCommandError::Worker(error)),
    }
}

/// `/compact [instructions]`: admit a manual compaction (no result row: the
/// compaction is the outcome).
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

/// `/refine`: run the refinement (it commits its audit, outcome, and notice
/// rows) and record the applied-edit count in a hidden result row (the
/// outcome row renders the details).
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
    append_rows(
        conversation,
        vec![result_row(command, text, Visibility::Hidden)],
        cx,
    )
    .await
}

fn is_intent(spec: &CheckSpec) -> bool {
    matches!(spec, CheckSpec::Intent { .. })
}

/// `/accept`: the acceptance checks of the conversation, as its owner:
/// status, a check added to the current ones, the intent judge on or off,
/// the cap of returns, clear.
/// Any change starts a new revision: every check has to pass again.
async fn execute_accept(
    session: &EukheSession,
    conversation: &Conversation,
    command: &SessionCommand,
    outcome: &mut SessionCommandOutcome,
    cx: &Context,
) -> Result<(), SessionCommandError> {
    let asked = parse_accept_command(&command.args).ok_or(SessionCommandError::AcceptUsage)?;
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
            let check = bend_check(cwd, &entry, strength).map_err(SessionCommandError::Accept)?;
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
            let checks: Vec<CheckSpec> = specs(&current)
                .into_iter()
                .filter(|spec| !is_intent(spec))
                .collect();
            set_acceptance(harness, id, owner_checks(checks, on), None, cwd, cx).await?
        }
    };
    let text = format_acceptance_status(&state)?;
    outcome.acceptance = Some(state);
    append_rows(
        conversation,
        vec![result_row(command, text, Visibility::Shown)],
        cx,
    )
    .await
}

/// The checks `all` with `check` added: the first check brings the intent
/// judge; later ones keep whether it is there, and it stays last.
fn with_check(all: Vec<CheckSpec>, check: CheckSpec) -> Vec<CheckSpec> {
    let intent = all.is_empty() || all.iter().any(is_intent);
    let mut checks: Vec<CheckSpec> = all.into_iter().filter(|spec| !is_intent(spec)).collect();
    checks.push(check);
    owner_checks(checks, intent)
}

/// `/auto`: status, on (the run's checks and the limits its removed
/// options ask, which go on the session's budget), off, or a task: on,
/// then the task submitted as the user's message. Each appends the
/// `autonomous_status` row.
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
            let status =
                set_autonomous(harness, &budget, id, AutonomousChange::Off, cwd, cx).await?;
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
            append_rows(conversation, vec![row], cx).await
        }
    }
}

/// Parse `/force <tool> [--tries <n>]`: the tool and its retries per
/// forced run (default 1).
///
/// # Errors
///
/// [`SessionCommandError::ForceUsage`] when the tool is missing or
/// `--tries` has no non-negative integer.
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

/// `/dynamic-workflow [--size <size>] <request>`: submit the request as a
/// user turn that asks for one `workflow` tool call of the chosen size
/// (the `workflow.size` setting when no `--size` is given).
async fn execute_dynamic_workflow(
    session: &EukheSession,
    conversation: &Conversation,
    command: &SessionCommand,
    outcome: &mut SessionCommandOutcome,
    cx: &Context,
) -> Result<(), SessionCommandError> {
    let parsed = parse_dynamic_workflow_args(&command.args)?;
    let manager = session.deps().settings.manager();
    let size = parsed.size.unwrap_or_else(|| manager.get_workflow_size());
    let limits = effective_limits(size, manager.get_subagent_max_concurrency());
    let request_json = serde_json::Value::String(parsed.request.clone());
    let text = format!(
        "Run this request as a dynamic workflow: author one orchestration script and run it with one `workflow` tool call, with `size: \"{size}\"` and `args: {request_json}`. Size {size}: at most {concurrency} agents at once and {max_agents} in total; plan the work to fit. Give each agent a short `label`, use `meta.phases` and `phase()` for the stages. The run goes on in the background: tell me it started, then end your turn; when its result message arrives, summarize the result for me.\n\nRequest: {request}",
        size = size.as_str(),
        concurrency = limits.concurrency,
        max_agents = limits.max_agents,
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

/// `/remind` and `/force`: put `layer` on the Director stack of the
/// conversation, and report `text` in a shown result row.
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
    append_rows(
        conversation,
        vec![result_row(command, text, Visibility::Shown)],
        cx,
    )
    .await
}
