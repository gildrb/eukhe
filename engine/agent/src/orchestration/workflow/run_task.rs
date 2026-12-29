use eukhe_ai::utils::text::MessageContent;
use std::sync::Arc;

use eukhe_chord::context::Context;
use eukhe_chord::json::{from_json, to_json};
use eukhe_durable::codemode::{run_codemode_task, CodemodeToolOptions, CODEMODE_RUN_DOC};
use eukhe_durable::harness::types::{
  ConversationHandle, InputSubmissionDraft, Submission, ToolExecutionResult, WhenBusy,
};
use eukhe_durable::session::{SessionError, SessionResult, TaskDefinitionRef, Tx};
use eukhe_durable::tasks::{
  define_task, AnyTask, NextTaskState, RunningTask, Task, TaskDefinition, TaskRuntime,
};
use eukhe_durable::types::{ConversationId, TaskId, TaskOptions, TaskOutcome, TaskOwnership};
use eukhe_types::input_origin::{InputOrigin, Report};
use eukhe_types::job::{CellStatus, JobId};
use eukhe_types::pi_ai::UserContent;
use eukhe_types::workflow::WorkflowRunState;
use serde::{Deserialize, Serialize};

use super::run_doc::{no_record, read_runs, required_run, tx_put_run, RunRecord};
use super::{cancel_agents, return_batches};
use crate::lifecycle::deps::{HarnessCell, SessionClosing};
use crate::orchestration::children::{report_step, Fate, ReportStep};

pub(crate) const RUN_TASK_KIND: &str = "eukhe.workflow.run";
const CANCELLED_BY_USER: &str = "Cancelled by user";

pub(crate) struct RunServices {
  pub(crate) options: Arc<CodemodeToolOptions>,
  pub(crate) harness: HarnessCell,
  pub(crate) closing: SessionClosing,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub(crate) enum RunTaskInput {
  Run { code: String },
  Report { owed: OwedReport },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct OwedReport {
  pub(crate) run: u64,
  pub(crate) report: RunReport,
  pub(crate) withdrawn: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RunReport {
  pub(crate) status: CellStatus,
  pub(crate) body: String,
}

impl RunReport {
  pub(super) fn ended(run_id: &str, record: &RunRecord, output: &str) -> Self {
    let (status, word, retried) = match &record.state {
      WorkflowRunState::Done if record.has_failures() => (CellStatus::Error, "failed", true),
      WorkflowRunState::Done => (CellStatus::Ok, "done", false),
      WorkflowRunState::Failed { .. } => (CellStatus::Error, "failed", true),
      WorkflowRunState::Cancelled => (CellStatus::Aborted, "cancelled", true),
      WorkflowRunState::Running => (CellStatus::Error, "running", true),
    };
    let reusable = record.reusable();
    let resume = if retried && reusable > 0 {
      format!("A rerun with resume: \"{run_id}\" reuses the {reusable} agents that finished.")
    } else {
      String::new()
    };
    let header = format!("workflow run {run_id} ({}): {word}", record.meta.name);
    let body = [header, record.problem_report(), resume, output.to_owned()]
      .into_iter()
      .filter(|part| !part.is_empty())
      .collect::<Vec<_>>()
      .join("\n");
    Self { status, body }
  }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "phase", rename_all = "camelCase")]
pub(crate) enum RunCheckpoint {
  Run,
  Report { report: RunReport, withdrawn: u32 },
}

pub(crate) type RunTask = Task<RunTaskInput, RunCheckpoint, WorkflowRunState, ()>;
type Runtime = TaskRuntime<RunTaskInput, RunCheckpoint, WorkflowRunState, ()>;
type Running = RunningTask<RunTaskInput, RunCheckpoint, WorkflowRunState>;
type PhaseFuture = futures::future::BoxFuture<'static, SessionResult<()>>;

/// # Errors
pub(crate) fn report_job(run: u64) -> SessionResult<JobId> {
  JobId::new(format!("workflow-{run}")).map_err(|error| SessionError::error(error.to_string()))
}

pub(crate) fn report_request_id(run: u64, ordinal: u32) -> String {
  format!("workflow:{run}:report:{ordinal}")
}

pub(crate) fn run_task(services: &Arc<RunServices>) -> RunTask {
  let phase = |handler: fn(Arc<RunServices>, Running, Runtime, Context) -> PhaseFuture| {
    let services = Arc::clone(services);
    move |task: Running, runtime: Runtime, cx: Context| {
      handler(Arc::clone(&services), task, runtime, cx)
    }
  };
  define_task(
    TaskDefinition::new(
      RUN_TASK_KIND,
      1,
      |input: &RunTaskInput| {
        Ok(if let RunTaskInput::Report { owed } = input {
          RunCheckpoint::Report {
            report: owed.report.clone(),
            withdrawn: owed.withdrawn,
          }
        } else {
          RunCheckpoint::Run
        })
      },
      phase(|services, task, runtime, cx| Box::pin(abort(services, task, runtime, cx))),
    )
    .phase(
      "run",
      phase(|services, task, runtime, cx| Box::pin(run(services, task, runtime, cx))),
    )
    .phase(
      "report",
      phase(|services, task, runtime, cx| Box::pin(report(services, task, runtime, cx))),
    ),
  )
}

fn run_of(task: &Running) -> u64 {
  if let RunTaskInput::Report { owed } = &task.input {
    owed.run
  } else {
    task.id.get()
  }
}

pub(super) async fn create_background_task(
  tx: &Tx,
  definition: Arc<dyn TaskDefinitionRef>,
  conversation_id: ConversationId,
  input: &RunTaskInput,
) -> SessionResult<TaskId> {
  tx.create_task(
    definition,
    to_json(input)?,
    TaskOptions {
      ownership: TaskOwnership::Conversation,
      conversation_id: Some(conversation_id),
      background: Some(true),
      abandon_on_restart: None,
    },
  )
  .await
}

async fn release_agents(
  services: &RunServices,
  conversation_id: ConversationId,
  run_id: &str,
  cx: &Context,
) -> SessionResult<()> {
  let harness = services.harness.require()?;
  cancel_agents(&harness, conversation_id, run_id, cx)
    .await
    .map_err(|error| SessionError::error(format!("{error:#}")))?;
  return_batches(&harness, conversation_id, run_id, cx)
    .await
    .map_err(|error| SessionError::error(format!("{error:#}")))
}

pub(super) async fn script(
  services: &RunServices,
  task: &Running,
  runtime: &Runtime,
  code: &str,
  cx: &Context,
) -> SessionResult<ToolExecutionResult> {
  let mut source = super::migration::prepare(code)?;
  let options = match &mut source {
    super::migration::Source::Current(_) => Arc::clone(&services.options),
    super::migration::Source::V3(code) => {
      let conversation_id = task.conversation_id;
      let task_id = task.id;
      let run_id = task_id.to_string();
      runtime
        .commit(
          move |tx, _current| async move {
            let mut record = required_run(&tx, conversation_id, &run_id).await?;
            if record.replay_version < super::WORKFLOW_MODULE_VERSION {
              let codemode = tx.doc(&CODEMODE_RUN_DOC, task_id.erase()).await?;
              let completed = codemode
                .get("result")?
                .map(|stored| -> SessionResult<ToolExecutionResult> {
                  Ok(from_json(&stored.to_value()?)?)
                })
                .transpose()?;
              record.replay_store_committed =
                completed.is_some_and(|result| result.is_error != Some(true));
              codemode.delete("result".to_owned())?;
              record.replay_version = super::WORKFLOW_MODULE_VERSION;
              tx_put_run(&tx, conversation_id, &run_id, &mut record).await?;
            }
            Ok(None)
          },
          cx,
        )
        .await?;
      let runs = read_runs(runtime.backend().as_ref(), conversation_id, cx).await?;
      let run_id = task_id.to_string();
      let Some(record) = runs.runs.get(&run_id) else {
        return Err(::core::convert::Into::into(no_record(&run_id)));
      };
      let boundary = if record.replay_store_committed {
        super::migration::StoreBoundary::Committed
      } else {
        super::migration::StoreBoundary::Pending
      };
      *code = super::migration::completion_source(code, boundary);
      super::migration::options(&services.options, record.concurrency)?
    }
  };
  run_codemode_task(
    options,
    Arc::clone(runtime.backend()),
    cx.clone(),
    source.code(),
  )
  .await
}

async fn run(
  services: Arc<RunServices>,
  task: Running,
  runtime: Runtime,
  cx: Context,
) -> SessionResult<()> {
  let (RunTaskInput::Run { code }, RunCheckpoint::Run) = (&task.input, &task.checkpoint) else {
    return Err(SessionError::error("workflow run phase without its script"));
  };
  let (conversation_id, run_id) = (task.conversation_id, task.id.to_string());
  let outcome = script(&services, &task, &runtime, code, &cx).await;
  if let Some(reason) = runtime.signal().reason() {
    return Err(SessionError::Aborted(reason));
  }
  let (failed, output) = (outcome).map_or_else(
    |error| (true, error.to_string()),
    |result| {
      (
        result.is_error == Some(true),
        result
          .output
          .as_deref()
          .unwrap_or_default()
          .content_text("\n")
          .into_owned(),
      )
    },
  );
  let state = if failed {
    WorkflowRunState::Failed {
      error: output.clone(),
    }
  } else {
    WorkflowRunState::Done
  };
  release_agents(&services, conversation_id, &run_id, &cx).await?;
  runtime
    .commit(
      move |tx, _current| async move {
        let mut record = required_run(&tx, conversation_id, &run_id).await?;
        record.finish(state);
        tx_put_run(&tx, conversation_id, &run_id, &mut record).await?;
        Ok(Some(NextTaskState::Running {
          checkpoint: RunCheckpoint::Report {
            report: RunReport::ended(&run_id, &record, &output),
            withdrawn: 0,
          },
        }))
      },
      &cx,
    )
    .await
}

async fn owner(
  runtime: &Runtime,
  task: &Running,
  cx: &Context,
) -> SessionResult<Arc<dyn ConversationHandle>> {
  runtime
    .conversation(task.conversation_id, cx)
    .await?
    .ok_or_else(|| {
      SessionError::error(format!(
        "workflow run task {} lost its conversation {}",
        task.id, task.conversation_id
      ))
    })
}

async fn submit_report(
  services: &RunServices,
  runtime: &Runtime,
  task: &Running,
  report: &RunReport,
  ordinal: u32,
  cx: &Context,
) -> SessionResult<Arc<dyn Submission>> {
  let run = run_of(task);
  let header = Report::JobSettled {
    job: report_job(run)?,
    status: report.status,
  };
  let conversation = owner(runtime, task, cx).await?;
  let draft = InputSubmissionDraft {
    request_id: Some(report_request_id(run, ordinal)),
    content: UserContent::Text(header.render(&report.body)),
    when_busy: Some(WhenBusy::FollowUp),
    origin: InputOrigin::Report { report: header },
    entry: None,
  };
  if let Some(submitted) = services
    .closing
    .admit(|| conversation.submit(draft, cx))
    .await
  {
    submitted
  } else {
    Err(SessionError::Aborted(runtime.signal().cancelled().await))
  }
}

async fn report(
  services: Arc<RunServices>,
  task: Running,
  runtime: Runtime,
  cx: Context,
) -> SessionResult<()> {
  let RunCheckpoint::Report { report, withdrawn } = &task.checkpoint else {
    return Err(SessionError::error(
      "workflow report phase without its checkpoint",
    ));
  };
  let withdrawn = *withdrawn;
  let (conversation_id, run_id) = (task.conversation_id, run_of(&task).to_string());
  let signal = runtime.signal();
  let mut fate: Option<Fate<Arc<dyn Submission>>> = None;
  let again = loop {
    fate = Some(match report_step(withdrawn, fate)? {
      ReportStep::Submit(ordinal) => {
        if withdrawn > 0 {
          let conversation = owner(&runtime, &task, &cx).await?;
          tokio::select! {
              idle = conversation.wait_for_idle(&cx) => idle?,
              reason = signal.cancelled() => return Err(SessionError::Aborted(reason)),
          }
        }
        let submission = submit_report(&services, &runtime, &task, report, ordinal, &cx).await?;
        let run_id = run_id.clone();
        runtime
          .commit(
            move |tx, _current| async move {
              let mut record = required_run(&tx, conversation_id, &run_id).await?;
              record.settled = true;
              tx_put_run(&tx, conversation_id, &run_id, &mut record).await?;
              Ok(None)
            },
            &cx,
          )
          .await?;
        Fate::Queued(submission)
      }
      ReportStep::Wait(submission) => {
        let settled = tokio::select! {
            settled = submission.wait(&cx) => settled?,
            reason = signal.cancelled() => return Err(SessionError::Aborted(reason)),
        };
        Fate::of(&settled.state, submission)
      }
      ReportStep::Again(withdrawn) => break Some(withdrawn),
      ReportStep::Done => break None,
    });
  };
  let again = again.map(|withdrawn| RunCheckpoint::Report {
    report: report.clone(),
    withdrawn,
  });
  runtime
    .commit(
      move |tx, _current| async move {
        if let Some(checkpoint) = again {
          return Ok(Some(NextTaskState::Running { checkpoint }));
        }
        let record = required_run(&tx, conversation_id, &run_id).await?;
        Ok(Some(NextTaskState::Terminal {
          outcome: TaskOutcome::Completed {
            result: record.state,
          },
        }))
      },
      &cx,
    )
    .await
}

async fn abort(
  services: Arc<RunServices>,
  task: Running,
  runtime: Runtime,
  cx: Context,
) -> SessionResult<()> {
  let (conversation_id, run) = (task.conversation_id, run_of(&task));
  let run_id = run.to_string();
  let carried = if let RunCheckpoint::Report { report, withdrawn } = task.checkpoint {
    Some((report, withdrawn))
  } else {
    release_agents(&services, conversation_id, &run_id, &cx).await?;
    None
  };
  let Some(definition) = runtime
    .registry()
    .task(RUN_TASK_KIND)
    .map(AnyTask::as_definition_ref)
  else {
    return Err(::core::convert::Into::into(SessionError::error(format!(
      "{RUN_TASK_KIND} is not defined"
    ))));
  };
  runtime
    .commit(
      move |tx, _current| async move {
        let mut record = required_run(&tx, conversation_id, &run_id).await?;
        record.finish(WorkflowRunState::Cancelled);
        let (report, withdrawn) = carried.unwrap_or_else(|| {
          let finished = record.finished_answers();
          let output = if finished.is_empty() {
            CANCELLED_BY_USER.to_owned()
          } else {
            format!("{CANCELLED_BY_USER}. Agents that finished:\n{finished}")
          };
          (RunReport::ended(&run_id, &record, &output), 0)
        });
        let input = RunTaskInput::Report {
          owed: OwedReport {
            run,
            report,
            withdrawn,
          },
        };
        let reporter = create_background_task(&tx, definition, conversation_id, &input).await?;
        record.reporter = Some(reporter.get());
        record.settled = false;
        tx_put_run(&tx, conversation_id, &run_id, &mut record).await?;
        Ok(Some(NextTaskState::Terminal {
          outcome: TaskOutcome::Aborted {
            reason: Some(CANCELLED_BY_USER.to_owned()),
            result: Some(record.state),
          },
        }))
      },
      &cx,
    )
    .await
}
