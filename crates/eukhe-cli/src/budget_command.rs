//! `eukhe budget`: read and change a budget account from the command line.
//!
//! An account is the budget a task tree spends from: a session's (named by
//! its session id), or the daemon's (`daemon`, the default), which every
//! provider request that belongs to no task spends from (the shared chat's
//! compactor, `eukhe chat`, `eukhe provider`, the tiny-model commands). A
//! session that runs in a daemon is read and changed through the daemon
//! (`get_budget`, `set_budget`, `add_budget`, `audit_budget`), so its
//! surfaces hear of the change; every other account is read and written in
//! its ledger file (`<agent dir>/budgets/`), under the ledger's lock.

use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result};
use eukhe_client::daemon_client::DaemonClient;
use eukhe_core::durable::budget::{BudgetGate, DAEMON_ACCOUNT};
use eukhe_tui::budget_text;
use eukhe_types::budget::{BudgetAmounts, BudgetDimension, BudgetLimits, BudgetReport};
use eukhe_types::budget_input::{self, BudgetTextError};
use eukhe_types::daemon::{BudgetAudit, DaemonCommand};
use serde_json::{json, Map, Value};

use crate::public_command::{finish, run_parsed, ArgumentError};

/// What the command does to the account.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Verb {
    Show,
    Set,
    Add,
    Audit,
}

/// How the answer prints.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Output {
    Text,
    Json,
}

/// The parsed `eukhe budget` invocation.
#[derive(Debug, PartialEq, Eq)]
struct BudgetCommand {
    verb: Verb,
    /// `daemon` or a session id.
    account: String,
    /// The amounts of `set` and `add` (each named dimension's).
    amounts: BudgetLimits,
    output: Output,
    /// `--daemon-socket`: the daemon a live session is looked up in.
    daemon_socket: Option<String>,
}

/// Why the `budget` arguments do not parse.
#[derive(Debug, PartialEq, Eq, thiserror::Error)]
enum BudgetUsageError {
    #[error(transparent)]
    Command(#[from] ArgumentError),
    #[error("unknown option: {0}")]
    UnknownOption(String),
    #[error("unexpected argument: {0}")]
    Operand(String),
    #[error("{0} requires a value")]
    MissingValue(String),
    #[error("{0} is given twice")]
    Repeated(String),
    #[error("budget {0} takes no amounts")]
    AmountsNotTaken(&'static str),
    #[error("budget {0} needs at least one of --cost, --tokens, --time, --tool-calls, --requests")]
    NoAmount(&'static str),
    #[error(transparent)]
    Amount(#[from] BudgetTextError),
}

/// The shared dimension name after -- or the run's --budget- prefix.
pub(crate) fn amount_dimension(option: &str) -> Option<BudgetDimension> {
    match option {
        "cost" => Some(BudgetDimension::Cost),
        "tokens" => Some(BudgetDimension::Tokens),
        "time" => Some(BudgetDimension::Time),
        "tool-calls" | "calls" => Some(BudgetDimension::ToolCalls),
        "requests" => Some(BudgetDimension::Requests),
        _ => None,
    }
}

/// Parse the subcommand and its options.
fn parse_budget_command(args: &[String]) -> Result<BudgetCommand, BudgetUsageError> {
    let subcommand = args.first().ok_or(ArgumentError::Missing("budget"))?;
    let verb = match subcommand.as_str() {
        "show" => Verb::Show,
        "set" => Verb::Set,
        "add" => Verb::Add,
        "audit" => Verb::Audit,
        other => return Err(ArgumentError::unknown("budget", other).into()),
    };
    let mut account: Option<String> = None;
    let mut daemon_socket: Option<String> = None;
    let mut amounts = BudgetLimits::default();
    let mut output = Output::Text;
    let mut rest = args[1..].iter();
    while let Some(arg) = rest.next() {
        let (option, inline) = arg
            .split_once('=')
            .filter(|(option, _)| option.starts_with("--"))
            .map_or((arg.as_str(), None), |(option, value)| {
                (option, Some(value))
            });
        let mut value = || {
            inline
                .or_else(|| rest.next().map(String::as_str))
                .ok_or_else(|| BudgetUsageError::MissingValue(option.to_owned()))
        };
        match option {
            "--json" => output = Output::Json,
            "--account" => {
                if account.replace(value()?.to_owned()).is_some() {
                    return Err(BudgetUsageError::Repeated(option.to_owned()));
                }
            }
            "--daemon-socket" => daemon_socket = Some(value()?.to_owned()),
            _ => match option.strip_prefix("--").and_then(amount_dimension) {
                Some(dimension) => {
                    let amount = budget_input::parse_amount(dimension, option, value()?)?;
                    if amounts.get(dimension).is_some() {
                        return Err(BudgetUsageError::Repeated(option.to_owned()));
                    }
                    amounts = amounts.with(dimension, Some(amount));
                }
                None if option.starts_with('-') => {
                    return Err(BudgetUsageError::UnknownOption(option.to_owned()));
                }
                None => return Err(BudgetUsageError::Operand(arg.clone())),
            },
        }
    }
    match verb {
        Verb::Show | Verb::Audit if !amounts.is_unlimited() => {
            return Err(BudgetUsageError::AmountsNotTaken(verb_name(verb)));
        }
        Verb::Set | Verb::Add if amounts.is_unlimited() => {
            return Err(BudgetUsageError::NoAmount(verb_name(verb)));
        }
        Verb::Show | Verb::Audit | Verb::Set | Verb::Add => {}
    }
    Ok(BudgetCommand {
        verb,
        account: account.unwrap_or_else(|| DAEMON_ACCOUNT.to_owned()),
        amounts,
        output,
        daemon_socket,
    })
}

/// The subcommand's word.
fn verb_name(verb: Verb) -> &'static str {
    match verb {
        Verb::Show => "show",
        Verb::Set => "set",
        Verb::Add => "add",
        Verb::Audit => "audit",
    }
}

/// The amounts `add` adds: each named dimension's, the rest zero.
fn added(amounts: BudgetLimits) -> BudgetAmounts {
    BudgetDimension::ALL
        .into_iter()
        .fold(BudgetAmounts::default(), |sum, dimension| {
            sum.with(dimension, amounts.get(dimension).unwrap_or(0))
        })
}

/// What the account answered.
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(
    clippy::large_enum_variant,
    reason = "one answer per command, rendered once: boxing the report saves nothing"
)]
enum Answer {
    /// The budget after the command; `None`: the account has none.
    Report(Option<BudgetReport>),
    Audit(BudgetAudit),
}

/// Run the `budget` command; returns the process exit code.
pub fn run_budget_command(args: &[String]) -> i32 {
    // `eukhe budget on|off`: the principal's limits toggle.
    let toggle = match args {
        [word] if word == "on" => Some(true),
        [word] if word == "off" => Some(false),
        _ => None,
    };
    let print = |line: String| println!("{line}");
    if let Some(on) = toggle {
        return finish(set_limits(on, &crate::config::get_agent_dir()).map(print));
    }
    run_parsed("budget", parse_budget_command(args), |command| {
        let answer = through_daemon(&command)
            .unwrap_or_else(|| on_ledger(&command, &crate::config::get_agent_dir()));
        finish(answer.map(|answer| print(render(&command, &answer))))
    })
}

/// Write `budget.limits` (`on` or `off`) to the global config under
/// `agent_dir` and answer the line of the toggle: with limits on, the
/// numbers the active profile enforces; the plan clause when a provider
/// is logged in with a plan (an OAuth login in `auth.json`).
fn set_limits(on: bool, agent_dir: &Path) -> Result<String> {
    let cwd = std::env::current_dir().context("the working directory does not read")?;
    let mut settings = eukhe_core::settings::SettingsManager::create(&cwd, agent_dir);
    let mode = if on {
        eukhe_core::settings::BudgetLimitsMode::On
    } else {
        eukhe_core::settings::BudgetLimitsMode::Off
    };
    settings
        .set_budget_limits(mode)
        .context("budget.limits was not written")?
        .applied()?;
    if !on {
        return Ok(eukhe_daemon::limits_text::LIMITS_OFF.to_owned());
    }
    let plan = std::fs::read_to_string(agent_dir.join("auth.json"))
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .and_then(|document| {
            document.as_object().map(|providers| {
                providers.values().any(|credential| {
                    credential.get("type").and_then(Value::as_str) == Some("oauth")
                })
            })
        })
        .unwrap_or(false);
    let auth = if plan {
        eukhe_types::budget::AuthClass::Plan
    } else {
        eukhe_types::budget::AuthClass::ApiKey
    };
    Ok(eukhe_daemon::limits_text::on_line(
        auth,
        settings.get_budget_plan_reserve(),
        &settings.get_budget_profile(),
    ))
}

/// The answer of the daemon for a session's account: `None` for the
/// daemon's account, when no daemon answers on the socket, or when none of
/// its live sessions is the account's.
fn through_daemon(command: &BudgetCommand) -> Option<Result<Answer>> {
    if command.account == DAEMON_ACCOUNT {
        return None;
    }
    let socket: PathBuf =
        crate::interactive_mode::resolve_socket_path(command.daemon_socket.as_deref());
    let runtime = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(error) => return Some(Err(error.into())),
    };
    runtime.block_on(async {
        let (client, _events) =
            DaemonClient::connect_probe(&socket, crate::daemon_command::HELLO_TIMEOUT_MS)
                .await
                .ok()?;
        let listed = client
            .request_ok(DaemonCommand::List {
                id: None,
                all: Some(false),
                cwd: None,
                session_dir: None,
                include_client_owned: None,
                rest: Map::new(),
            })
            .await;
        let active = match listed {
            Ok(data) => live_address(&data, &command.account)?,
            Err(error) => return Some(Err(error)),
        };
        Some(match command.verb {
            Verb::Show => client.get_budget(&active).await.map(Answer::Report),
            Verb::Set => client
                .set_budget(&active, command.amounts.into())
                .await
                .map(|report| Answer::Report(Some(report))),
            Verb::Add => client
                .add_budget(&active, added(command.amounts))
                .await
                .map(|report| Answer::Report(Some(report))),
            Verb::Audit => client.audit_budget(&active).await.map(Answer::Audit),
        })
    })
}

/// The active session id of the live session whose session id is
/// `session_id`, in a `list` answer.
fn live_address(data: &Value, session_id: &str) -> Option<String> {
    data.get("sessions")?
        .as_array()?
        .iter()
        .find(|session| session.get("sessionId").and_then(Value::as_str) == Some(session_id))?
        .get("activeSessionId")?
        .as_str()
        .map(str::to_owned)
}

/// The command done on the account's ledger file under `agent_dir`.
fn on_ledger(command: &BudgetCommand, agent_dir: &Path) -> Result<Answer> {
    let gate = BudgetGate::side(agent_dir, &command.account);
    let answer = match command.verb {
        Verb::Show => gate
            .ledger()
            .report(&command.account)
            .map(Answer::Report)
            .map_err(anyhow::Error::from),
        Verb::Set => gate
            .set(command.amounts)
            .map(|report| Answer::Report(Some(report)))
            .map_err(anyhow::Error::from),
        Verb::Add => gate
            .add(added(command.amounts))
            .map(|report| Answer::Report(Some(report)))
            .map_err(anyhow::Error::from),
        Verb::Audit => gate
            .audit()
            .map(|audit| {
                Answer::Audit(BudgetAudit {
                    records: audit.records,
                    settled: audit.settled,
                    spent: audit.spent,
                    exact: audit.exact(),
                    first_mismatch: audit.first_mismatch,
                })
            })
            .map_err(anyhow::Error::from),
    };
    answer.with_context(|| format!("budget account {}", command.account))
}

/// The answer as the command prints it.
fn render(command: &BudgetCommand, answer: &Answer) -> String {
    match (command.output, answer) {
        (Output::Json, Answer::Report(budget)) => {
            json!({ "account": command.account, "budget": budget }).to_string()
        }
        (Output::Json, Answer::Audit(audit)) => {
            json!({ "account": command.account, "audit": audit }).to_string()
        }
        (Output::Text, Answer::Report(Some(report))) => format!(
            "{}: {}",
            command.account,
            budget_text::report_detail(report, budget_text::now_ms())
        ),
        (Output::Text, Answer::Report(None)) => {
            format!("{}: no budget set", command.account)
        }
        (Output::Text, Answer::Audit(audit)) => {
            format!("{}: {}", command.account, budget_text::audit_line(audit))
        }
    }
}

#[cfg(test)]
mod tests;
