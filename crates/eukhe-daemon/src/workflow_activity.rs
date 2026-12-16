//! The `workflow_activity` and `workflow_cancel` worker arms: the
//! `/workflows` view's lane over the main conversation's dynamic workflow
//! runs (`eukhe_core::durable::workflow`).

use eukhe_chord::context::BACKGROUND_CONTEXT;
use eukhe_core::durable::workflow::{cancel_run, snapshots};
use serde_json::{json, Value};

use crate::worker::{CommandResult, Worker};
use anyhow::bail;

impl Worker {
    /// `workflow_activity`: `{runs: [WorkflowRunSnapshot]}`, newest first.
    pub(crate) async fn handle_workflow_activity(&self) -> CommandResult {
        let hosted = self.ready_session()?;
        let main = hosted.main()?;
        let runs = snapshots(
            hosted.harness(),
            main.id(),
            &hosted.deps().session_id,
            &BACKGROUND_CONTEXT,
        )
        .await?;
        Ok(Some(json!({ "runs": runs })))
    }

    /// `workflow_cancel`: cancel the run `runId`; `{cancelled}` is `false`
    /// when no running run has that id.
    pub(crate) async fn handle_workflow_cancel(&self, payload: &Value) -> CommandResult {
        let Some(run_id) = payload
            .get("runId")
            .and_then(Value::as_str)
            .filter(|run| !run.is_empty())
        else {
            bail!("runId is required");
        };
        let hosted = self.ready_session()?;
        let main = hosted.main()?;
        let cancelled = cancel_run(hosted.harness(), main.id(), run_id, &BACKGROUND_CONTEXT)
            .await
            .map_err(|error| anyhow::anyhow!("{error:#}"))?;
        Ok(Some(json!({ "cancelled": cancelled })))
    }
}
