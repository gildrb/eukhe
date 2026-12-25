use std::sync::Arc;

use eukhe_durable::harness::types::{InputSubmissionDraft, WhenBusy};
use eukhe_types::input_origin::{InputOrigin, Report};
use eukhe_types::job::{CellStatus, JobId};
use eukhe_types::pi_ai::UserContent;
use serde::Deserialize;
use serde_json::{json, Value};

use super::super::HostCall;
use super::host::serve_with_error;
use super::{background, require_conversation, RlmRuntime};
use crate::durable::entries::input_entry;
use crate::durable::main_conversation::main_conversation_id;
use crate::durable::messages::JOB_SETTLED_CUSTOM_TYPE;

/// How a run left `running`, as the executor reports it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
enum RunEnd {
  /// Every state settled without an error.
  Done,
  /// A state errored (its failure policy ended the run, or the run
  /// finished with errored states).
  Failed,
  /// A limit, or a stop from the factory view, ended the run.
  Stopped,
  /// An `escalate` failure paused the run: the agent resumes or stops it.
  Paused,
}

const RUN_END_STATUSES: [CellStatus; 4] = [
  CellStatus::Ok,
  CellStatus::Error,
  CellStatus::Aborted,
  CellStatus::Error,
];

impl RunEnd {
  /// The report header's status: a paused run reports the failure that
  /// paused it.
  fn status(self) -> CellStatus {
    RUN_END_STATUSES[self as usize]
  }
}

/// One `factory.report` payload.
#[derive(Debug, Deserialize)]
struct FactoryReport {
  run_id: String,
  /// The milestone's ledger seq within the run.
  seq: u64,
  state: RunEnd,
  /// The report body: the run's outcome and its states by status.
  report: String,
}

pub(super) fn register(runtime: &Arc<RlmRuntime>) {
  let handler = serve_with_error(
    runtime,
    "the session ended before the report could be delivered",
    deliver,
  );
  runtime
    .deps
    .host_requests
    .register("factory.report", handler);
}

/// Admit the report into the conversation of the cell that sent it, else
/// the session's main conversation (a run's control loop outlives the cell
/// that started it). A closing session admits none.
async fn deliver(runtime: Arc<RlmRuntime>, call: HostCall) -> anyhow::Result<Value> {
  let report: FactoryReport = serde_json::from_value(call.data)
    .map_err(|error| anyhow::anyhow!("factory.report: {error}"))?;
  let job = JobId::new(format!("factory-{}", report.run_id))?;
  let cx = background();
  let harness = runtime.deps.harness.require()?;
  let conversation_id = if let Some(api) = &call.call {
    api.conversation_id()
  } else {
    main_conversation_id(&harness, &cx).await?
  };
  let conversation = require_conversation(&harness, conversation_id, &cx).await?;
  let status = report.state.status();
  let header = Report::JobSettled {
    job: job.clone(),
    status,
  };
  let text = header.render(&report.report);
  let entry = input_entry(
    JOB_SETTLED_CUSTOM_TYPE,
    UserContent::Text(text.clone()),
    true,
    Some(json!({ "job": job.as_str(), "status": status.label() })),
    InputOrigin::Report {
      report: header.clone(),
    },
  )?;
  let draft = InputSubmissionDraft {
    request_id: Some(format!("factory-report:{}:{}", report.run_id, report.seq)),
    content: UserContent::Text(text),
    when_busy: Some(WhenBusy::FollowUp),
    origin: InputOrigin::Report { report: header },
    entry: Some(entry),
  };
  let admitted = runtime
    .deps
    .closing
    .admit(|| conversation.submit(draft, &cx))
    .await;
  Ok(json!({ "admitted": admitted.transpose()?.is_some() }))
}
