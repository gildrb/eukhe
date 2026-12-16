//! The `/budget` command: show this session's budget, set one, add to it,
//! or audit its ledger. The daemon owns the ledger: the command sends
//! `get_budget`, `set_budget`, `add_budget` or `audit_budget` and shows
//! the reply as one row (the time left and the deadline of a budget with
//! a time limit included). The report it gets also moves the status
//! line's budget segment, like every `budget_update` after it.
use super::{AgentView, DaemonCommand, Duration, Map, SessionUi, Value, UI_REQUEST_TIMEOUT_MS};
use crate::budget_text;
use eukhe_types::budget::{BudgetAmounts, BudgetDimension, BudgetReport};
use eukhe_types::budget_input;
use eukhe_types::daemon::{BudgetAudit, BudgetLimitsReply};
use serde::Deserialize;

/// What a `/budget` line the command does not read is answered with.
const USAGE: &str = "Usage: /budget [on|off | set|add cost=<dollars> tokens=<n> time=<duration> calls=<n> requests=<n> | audit]";

enum BudgetResponse {
    Report,
    Audit,
    Limits(bool),
}

fn budget_request(
    args: &str,
    active_session_id: String,
) -> Result<(DaemonCommand, BudgetResponse), std::borrow::Cow<'static, str>> {
    let (verb, words) = args
        .split_once(char::is_whitespace)
        .map_or((args, ""), |(verb, words)| (verb, words.trim()));
    Ok(match verb {
        "" => (
            DaemonCommand::GetBudget {
                id: None,
                active_session_id,
                rest: Map::default(),
            },
            BudgetResponse::Report,
        ),
        "audit" if words.is_empty() => (
            DaemonCommand::AuditBudget {
                id: None,
                active_session_id,
                rest: Map::default(),
            },
            BudgetResponse::Audit,
        ),
        "on" | "off" if words.is_empty() => {
            let on = verb == "on";
            (
                DaemonCommand::SetBudgetLimits {
                    id: None,
                    active_session_id,
                    on,
                    rest: Map::default(),
                },
                BudgetResponse::Limits(on),
            )
        }
        "set" => (
            DaemonCommand::SetBudget {
                id: None,
                active_session_id,
                limits: budget_input::parse_limits(words).map_err(|error| error.to_string())?,
                standing: false,
                rest: Map::default(),
            },
            BudgetResponse::Report,
        ),
        "add" => {
            let limits =
                budget_input::parse_assignments(words).map_err(|error| error.to_string())?;
            let amounts = BudgetDimension::ALL
                .into_iter()
                .fold(BudgetAmounts::default(), |amounts, dimension| {
                    amounts.with(dimension, limits.get(dimension).unwrap_or(0))
                });
            (
                DaemonCommand::AddBudget {
                    id: None,
                    active_session_id,
                    amounts,
                    rest: Map::default(),
                },
                BudgetResponse::Report,
            )
        }
        _ => return Err(USAGE.into()),
    })
}

impl SessionUi {
    /// `/budget`: the report line, or `no budget set`. `/budget set
    /// cost=2 tokens=200k time=10m calls=50 requests=30` (any subset)
    /// gives a session without a budget one (time: a deadline that far
    /// from now); `/budget add cost=1 time=10m` adds to it (time moves the
    /// deadline); `/budget audit` replays the ledger. A line that does not
    /// parse stays in the editor with its error; a refusal of the daemon
    /// is the error row.
    pub(super) async fn handle_budget_command(
        &mut self,
        args: &str,
        text: &str,
        view: &mut AgentView,
    ) {
        let (command, response) = match budget_request(args, self.active_session_id.clone()) {
            Ok(request) => request,
            Err(error) => {
                view.editor.set_text(text);
                self.error_row(&error, view);
                return;
            }
        };
        match self.budget_line(command, response, view).await {
            Ok(line) => self.note(&line, view),
            Err(error) => self.error_row(&error, view),
        }
    }

    async fn budget_line(
        &mut self,
        command: DaemonCommand,
        response: BudgetResponse,
        view: &mut AgentView,
    ) -> Result<String, String> {
        let data = self
            .bounded_request(Duration::from_millis(UI_REQUEST_TIMEOUT_MS), command)
            .await
            .map_err(|error| format!("{error:#}"))?;
        let bad_budget =
            |error: serde_json::Error| format!("the budget reply does not read: {error}");
        match response {
            BudgetResponse::Audit => {
                BudgetAudit::deserialize(data.get("audit").unwrap_or(&Value::Null))
                    .map(|audit| budget_text::audit_line(&audit))
                    .map_err(|error| format!("the audit reply does not read: {error}"))
            }
            BudgetResponse::Report => {
                // `budget` is the report after the command, `null` without a
                // budget.
                let report = data
                    .get("budget")
                    .filter(|budget| !budget.is_null())
                    .map(BudgetReport::deserialize)
                    .transpose()
                    .map_err(bad_budget)?;
                let line = report.as_ref().map_or_else(
                    || "no budget set".to_string(),
                    |report| budget_text::report_detail(report, budget_text::now_ms()),
                );
                self.budget = report;
                view.chrome.budget.clone_from(&self.budget);
                Ok(line)
            }
            BudgetResponse::Limits(on) => {
                let reply = BudgetLimitsReply::deserialize(&data).map_err(bad_budget)?;
                view.chrome.limits_on = on;
                Ok(reply.text)
            }
        }
    }
}
