use std::sync::{Arc, Mutex, PoisonError, Weak};

use eukhe_bend::rules::job_notice::{self, Notice};
use eukhe_types::job::CellStatus;
use futures::FutureExt;
use serde_json::{json, Value};

use super::host::{optional, serve};
use super::wait::{self, ask_of, ended_json, job_json};
use super::RlmRuntime;
use crate::execution::kernel::shared::ExecuteStatus;
use crate::orchestration::jobs::{self, Job, JobEvent, JobResult};
use crate::session::{HostCall, JobSettledSink};

pub(crate) struct CellJobSettle {
  job: Job,
}

impl CellJobSettle {
  pub(crate) fn settle(
    self,
    execution: ExecuteStatus,
    output: String,
    sink: Option<&JobSettledSink>,
  ) {
    const SETTLES: [(CellStatus, Option<i64>); 4] = [
      (CellStatus::Ok, Some(0)),
      (CellStatus::Error, Some(1)),
      (CellStatus::Aborted, None),
      (CellStatus::Killed, None),
    ];
    let (status, exit) = SETTLES[execution as usize];
    let event = if let Some(code) = exit {
      JobEvent::Exited(code)
    } else {
      JobEvent::Killed
    };
    self.job.settle(JobResult { status, output }, sink);
    self.job.record(event);
  }
}

#[derive(Default)]
pub(crate) struct CellJobs {
  latest: Mutex<Option<Job>>,
}

impl CellJobs {
  pub(crate) fn start(&self, job: Job) -> CellJobSettle {
    *self.latest.lock().unwrap_or_else(PoisonError::into_inner) = Some(job.clone());
    CellJobSettle { job }
  }

  pub(crate) fn running(&self) -> Option<Job> {
    self
      .latest
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .as_ref()
      .filter(|job| job.is_running())
      .cloned()
  }
}

pub(super) fn register(runtime: &Arc<RlmRuntime>) {
  let registry = &runtime.deps.host_requests;
  registry.register("jobs.list", serve(runtime, list));
  let weak = Arc::downgrade(runtime);
  registry.register(
    "jobs.wait",
    Arc::new(move |mut call| {
      let prepared = weak
        .upgrade()
        .ok_or_else(|| anyhow::anyhow!(super::host::SESSION_ENDED))
        .and_then(|runtime| {
          let ask = ask_of(&call.data)?;
          let id = call
            .data
            .get("wait_id")
            .and_then(Value::as_str)
            .map(str::to_owned);
          Ok((ask, wait::Registered::new(&runtime.waits, id)))
        });
      let weak = Weak::clone(&weak);
      async move {
        let (ask, registered) = prepared?;
        let Some(runtime) = weak.upgrade() else {
          return Err(::core::convert::Into::into(anyhow::anyhow!(
            super::host::SESSION_ENDED
          )));
        };
        let signal = call.signal.take();
        let waiting = wait(runtime, call, ask, registered);
        if let Some(signal) = signal {
          tokio::select! {
            biased;
            () = signal.cancelled() => Ok(ended_json(&wait::Ended::Cancelled)),
            result = waiting => result,
          }
        } else {
          waiting.await
        }
      }
      .boxed()
    }),
  );
  registry.register("jobs.wait_event", serve(runtime, wait_event));
  registry.register("jobs.cancel", serve(runtime, cancel));
}

pub(super) fn job_id(value: &Value) -> Option<&str> {
  value.as_str().filter(|id| !id.is_empty())
}

pub(super) fn find_job(runtime: &RlmRuntime, id: &str) -> Option<Job> {
  runtime
    .deps
    .jobs
    .agent_jobs()
    .into_iter()
    .find(|job| job.id().as_str() == id)
}

#[tracing::instrument(skip_all)]
async fn list(runtime: Arc<RlmRuntime>, _call: HostCall) -> anyhow::Result<Value> {
  let jobs: Vec<Value> = runtime
    .deps
    .jobs
    .agent_jobs()
    .iter()
    .map(job_json)
    .collect();
  Ok(json!({ "jobs": jobs }))
}

#[tracing::instrument(skip_all)]
async fn wait(
  runtime: Arc<RlmRuntime>,
  call: HostCall,
  ask: wait::Ask,
  registered: wait::Registered,
) -> anyhow::Result<Value> {
  let context = super::background();
  let Some(target) = registered
    .resolve(runtime.target(call.call.as_ref(), &context))
    .await
  else {
    return Ok(ended_json(&wait::Ended::Cancelled));
  };
  let conversation = target?.0;
  let ended = wait::wait_registered(
    &runtime,
    conversation,
    ask,
    registered,
    std::future::pending(),
  )
  .await?;
  Ok(ended_json(&ended))
}

#[tracing::instrument(skip_all)]
async fn wait_event(runtime: Arc<RlmRuntime>, call: HostCall) -> anyhow::Result<Value> {
  let Some(id) = call.data.get("wait_id").and_then(Value::as_str) else {
    return Err(::core::convert::Into::into(anyhow::anyhow!(
      "jobs.wait_event: wait_id must be a string"
    )));
  };
  let local = optional(
    call.data.get("local"),
    |value| value.as_u64().and_then(|index| usize::try_from(index).ok()),
    || anyhow::anyhow!("jobs.wait_event: local must be an index"),
  )?;
  let cancel = call
    .data
    .get("cancel")
    .and_then(Value::as_bool)
    .unwrap_or(false);
  runtime.waits.event(id, local, cancel);
  Ok(json!({}))
}

#[tracing::instrument(skip_all)]
async fn cancel(runtime: Arc<RlmRuntime>, call: HostCall) -> anyhow::Result<Value> {
  let Some(id) = call.data.get("job").and_then(job_id) else {
    return Err(::core::convert::Into::into(anyhow::anyhow!(
      "jobs: job must be a non-empty job id string"
    )));
  };
  let Some(job) = find_job(&runtime, id) else {
    return Err(::core::convert::Into::into(anyhow::anyhow!(
      "jobs: unknown job {id:?}"
    )));
  };
  job.watch();
  job.kill();
  let settled = jobs::wait_until(
    tokio::time::Instant::now() + runtime.deps.blocking_budget(),
    job.ended(),
  )
  .await;
  let taken = matches!(settled, jobs::Wait::Settled(_));
  match job_notice::notice(None, taken) {
    Notice::Drop => {
      let _in_the_reply = job.take();
    }
    Notice::Wake => job.unwatch(runtime.deps.job_settled.as_ref()),
  }
  Ok(job_json(&job))
}
