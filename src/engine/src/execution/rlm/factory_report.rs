use std::sync::Arc;

use eukhe_durable::harness::types::{InputSubmissionDraft, WhenBusy};
use eukhe_types::input_origin::{InputOrigin, Report};
use eukhe_types::job::{CellStatus, JobId};
use eukhe_types::pi_ai::UserContent;
use serde::Deserialize;
use serde_json::{json, Value};

use super::host::serve_with_error;
use super::{background, require_conversation, RlmRuntime};
use crate::session::context::messages::JOB_SETTLED_CUSTOM_TYPE;
use crate::session::HostCall;
use crate::storage::entries::input_entry;
use crate::storage::main_conversation::main_conversation_id;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
enum RunEnd {
  Done,
  Failed,
  Stopped,
  Paused,
}

const RUN_END_STATUSES: [CellStatus; 4] = [
  CellStatus::Ok,
  CellStatus::Error,
  CellStatus::Aborted,
  CellStatus::Error,
];

impl RunEnd {
  fn status(self) -> CellStatus {
    RUN_END_STATUSES[self as usize]
  }
}

#[derive(Debug, Deserialize)]
struct FactoryReport {
  run_id: String,
  seq: u64,
  state: RunEnd,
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
