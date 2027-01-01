use std::collections::VecDeque;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock, Weak};

use eukhe_bend::rules::job_notice::{self, Notice, Stopper};
use eukhe_chord::context::BACKGROUND_CONTEXT;
use eukhe_core::orchestration::jobs::NoticeAdmission;
use eukhe_core::session::context::messages::create_job_settled_message;
use eukhe_core::session::submission::withdrawn::InputTurn;
use eukhe_core::session::{EukheSession, SessionConfig};
use eukhe_durable::harness::types::WhenBusy;
use eukhe_types::input_origin::InputOrigin;
use eukhe_types::job::{BashStopper, JobSettled};
use serde::Deserialize;
use serde_json::Value;
use tokio::sync::futures::Notified;
use tokio::sync::{Mutex as AsyncMutex, MutexGuard, Notify};

use eukhe_core::execution::kernel::shared::{host_handler, HostRequestHandlers};

use crate::agent_message_ingest::withdraw_queued;
use crate::worker::durable_host::SessionBinding;
use crate::worker::{
  lock_core, EventPump, InputRequest, RunAdmission, SessionCore, Worker, WorkerInputs,
};

#[derive(Debug, Clone, Copy)]
struct BashConsumedNotice<'a> {
  pid: u32,
  command: &'a str,
}

struct PendingNotice {
  request_id: String,
  pid: u32,
  command: String,
}

const NOTICE_HISTORY_LIMIT: usize = 1024;

struct NoticeSubmission<'a>(Option<MutexGuard<'a, VecDeque<PendingNotice>>>);

impl NoticeSubmission<'_> {
  fn commit(mut self) {
    if let Some(mut pending) = self.0.take() {
      if pending.len() > NOTICE_HISTORY_LIMIT {
        pending.pop_front();
      }
    }
  }
}

impl Drop for NoticeSubmission<'_> {
  fn drop(&mut self) {
    if let Some(pending) = &mut self.0 {
      pending.pop_back();
    }
  }
}

#[derive(Clone)]
enum WakeTarget {
  Worker {
    session: Arc<SessionBinding>,
    core: Arc<Mutex<SessionCore>>,
    events: Arc<EventPump>,
  },
  Headless(Arc<OnceLock<Weak<EukheSession>>>),
}

#[derive(Default)]
pub(crate) struct InFlight {
  count: AtomicUsize,
  changed: Notify,
}

impl InFlight {
  pub(crate) fn in_flight(&self) -> usize {
    self.count.load(Ordering::SeqCst)
  }

  pub(crate) fn changed(&self) -> Notified<'_> {
    self.changed.notified()
  }
}

pub(crate) struct Admitting(Arc<InFlight>);

impl Admitting {
  pub(crate) fn start(in_flight: &Arc<InFlight>) -> Self {
    in_flight.count.fetch_add(1, Ordering::SeqCst);
    Self(Arc::clone(in_flight))
  }
}

impl Drop for Admitting {
  fn drop(&mut self) {
    self.0.count.fetch_sub(1, Ordering::SeqCst);
    self.0.changed.notify_waiters();
  }
}

#[derive(Clone)]
pub(crate) struct JobNotices {
  target: WakeTarget,
  pending: Arc<AsyncMutex<VecDeque<PendingNotice>>>,
  in_flight: Arc<InFlight>,
}

impl JobNotices {
  fn new(worker: &Worker, binding: &Arc<SessionBinding>) -> Self {
    Self::with_target(WakeTarget::Worker {
      session: Arc::clone(binding),
      core: Arc::clone(&worker.core),
      events: Arc::clone(&worker.events),
    })
  }

  fn with_target(target: WakeTarget) -> Self {
    let in_flight = match &target {
      WakeTarget::Worker { session, .. } => Arc::clone(&session.wakes),
      WakeTarget::Headless(_) => Arc::default(),
    };
    Self {
      target,
      pending: Arc::default(),
      in_flight,
    }
  }

  async fn begin_submission(
    &self,
    settled: JobSettled,
    request_id: String,
  ) -> NoticeSubmission<'_> {
    match settled {
      JobSettled::Bash { pid, command, .. } => {
        let mut pending = self.pending.lock().await;
        pending.push_back(PendingNotice {
          request_id,
          pid,
          command,
        });
        NoticeSubmission(Some(pending))
      }
      JobSettled::Cell { .. } | JobSettled::Shell { .. } => NoticeSubmission(None),
    }
  }

  fn sink(&self) -> eukhe_core::session::JobSettledSink {
    let notices = self.clone();
    Arc::new(move |settled: JobSettled, admission: NoticeAdmission| {
      let admitting = Admitting::start(&notices.in_flight);
      let notices = notices.clone();
      tokio::spawn(async move {
        if let Err(error) = notices.deliver(settled).await {
          eprintln!("eukhe settled job not delivered: {error:#}");
        }
        drop(admission);
        drop(admitting);
      });
    })
  }

  pub(crate) fn register(&self, handlers: &mut HostRequestHandlers) {
    let completion = self.clone();
    handlers.register(
      "bash.completed",
      host_handler(move |payload| {
        let notices = completion.clone();
        async move {
          let settled = validate_completion(&payload.data)?;
          let admitting = Admitting::start(&notices.in_flight);
          notices.deliver(settled).await?;
          drop(admitting);
          Ok(serde_json::json!({}))
        }
      }),
    );
    let consumed = self.clone();
    handlers.register(
      "bash.consumed",
      host_handler(move |payload| {
        let notices = consumed.clone();
        async move {
          let notice = validate_consumed(&payload.data)?;
          notices.withdraw(notice).await?;
          Ok(serde_json::json!({}))
        }
      }),
    );
  }

  async fn deliver(&self, settled: JobSettled) -> anyhow::Result<()> {
    match job_notice::notice(stopper_of(&settled), false) {
      Notice::Drop => return Ok(()),
      Notice::Wake => {}
    }
    let row = create_job_settled_message(&settled, crate::util::now_ms());
    let report = settled.report();
    let request_id = format!("job-settled:{}", uuid::Uuid::new_v4());
    let request = InputRequest {
      text: row.content.text(),
      images: Vec::new(),
      custom_row: Some(crate::workspace::session_custom::custom_row_value(&row)),
      when_busy: WhenBusy::Steer,
      request_id: Some(request_id.clone()),
      origin: InputOrigin::Report { report },
    };
    match &self.target {
      WakeTarget::Worker {
        session,
        core,
        events,
      } => {
        {
          let core = lock_core(core);
          if !core.created || core.shutdown_requested {
            return Ok(());
          }
        }
        let Some(hosted) = session.current() else {
          return Ok(());
        };
        let admission = RunAdmission::enter(core).await;
        let inputs = WorkerInputs::new(&hosted, core, events)?;
        let turn = InputTurn::enter(&inputs).await;
        if session.current().is_none() {
          return Ok(());
        }
        let draft = request.into_draft()?;
        let submission = self.begin_submission(settled, request_id).await;
        turn.submit(draft).await?;
        submission.commit();
        drop(admission);
      }
      WakeTarget::Headless(slot) => {
        let Some(session) = slot.get().and_then(Weak::upgrade) else {
          return Ok(());
        };
        let draft = request.draft()?;
        let submission = self.begin_submission(settled, request_id).await;
        session.main().submit(draft, &BACKGROUND_CONTEXT).await?;
        submission.commit();
      }
    }
    Ok(())
  }

  async fn withdraw(&self, notice: BashConsumedNotice<'_>) -> anyhow::Result<()> {
    let (harness, main, inputs) = match &self.target {
      WakeTarget::Worker {
        session,
        core,
        events,
      } => {
        let Some(hosted) = session.current() else {
          return Ok(());
        };
        (
          hosted.harness().clone(),
          hosted.main()?,
          Some(WorkerInputs::new(&hosted, core, events)?),
        )
      }
      WakeTarget::Headless(slot) => {
        let Some(session) = slot.get().and_then(Weak::upgrade) else {
          return Ok(());
        };
        (session.harness().clone(), session.main(), None)
      }
    };
    let turn = if let Some(inputs) = &inputs {
      Some(InputTurn::enter(inputs).await)
    } else {
      None
    };
    if matches!(&self.target, WakeTarget::Worker { session, .. } if session.current().is_none()) {
      return Ok(());
    }
    let mut pending = self.pending.lock().await;
    while let Some(index) = pending
      .iter()
      .position(|entry| entry.pid == notice.pid && entry.command == notice.command)
    {
      let request_id = &pending[index].request_id;
      let row_id = format!("{request_id}:row");
      let withdrawn = withdraw_queued(&harness, &main, |queued| {
        queued == request_id.as_str() || queued == row_id.as_str()
      })
      .await?;
      let parked = if let Some(turn) = &turn {
        turn.cancel(request_id).await?
      } else {
        false
      };
      pending.remove(index);
      if parked || withdrawn {
        break;
      }
    }
    Ok(())
  }
}

impl Worker {
  pub(crate) fn wire_session_host(&self, request: &mut crate::worker::durable_host::HostRequest) {
    let config = &mut request.config;
    let storage_dir = config.storage.directory();
    config.cron = Some(self.kernel_cron_wiring(
      &config.session_id,
      storage_dir.as_deref(),
      &config.cwd.to_string_lossy(),
    ));
    let notices = JobNotices::new(self, &request.binding);
    let handlers = config
      .extra_host_handlers
      .get_or_insert_with(HostRequestHandlers::default);
    notices.register(handlers);
    if let Some(children) = &request.rlm_children {
      self.register_agent_messaging(handlers, children, &request.own_summary);
    }
    config.job_settled = Some(notices.sink());
  }
}

#[derive(Clone)]
pub struct HeadlessWakes {
  session: Arc<OnceLock<Weak<EukheSession>>>,
  notices: JobNotices,
}

impl Default for HeadlessWakes {
  fn default() -> Self {
    let session = Arc::new(OnceLock::new());
    Self {
      notices: JobNotices::with_target(WakeTarget::Headless(Arc::clone(&session))),
      session,
    }
  }
}

impl HeadlessWakes {
  pub fn wire(&self, config: &mut SessionConfig) {
    let handlers = config
      .extra_host_handlers
      .get_or_insert_with(HostRequestHandlers::default);
    self.notices.register(handlers);
    config.job_settled = Some(self.notices.sink());
  }

  pub fn bind(&self, session: &Arc<EukheSession>) {
    let _first_bind_wins = self.session.set(Arc::downgrade(session));
  }

  #[must_use]
  pub fn in_flight(&self) -> usize {
    self.notices.in_flight.in_flight()
  }

  pub fn changed(&self) -> Notified<'_> {
    self.notices.in_flight.changed()
  }
}

fn stopper_of(settled: &JobSettled) -> Option<Stopper> {
  match settled {
    JobSettled::Bash { stopped_by, .. } => stopped_by.map(|by| match by {
      BashStopper::Agent => Stopper::Agent,
      BashStopper::User => Stopper::User,
      BashStopper::Interrupt => Stopper::Interrupt,
    }),
    JobSettled::Cell { .. } | JobSettled::Shell { .. } => None,
  }
}

fn validate_completion(data: &Value) -> anyhow::Result<JobSettled> {
  let consumed = validate_consumed(data)?;
  let Some(exit_code) = data.get("exitCode").and_then(Value::as_i64) else {
    return Err(::core::convert::Into::into(anyhow::anyhow!(
      "bash.completed exitCode must be an integer"
    )));
  };
  let stopped_by = data
    .get("stoppedBy")
    .map(|stopper| {
      BashStopper::deserialize(stopper).map_err(|error| {
        anyhow::anyhow!("bash.completed stoppedBy {stopper} is not a stopper: {error}")
      })
    })
    .transpose()?;
  Ok(JobSettled::Bash {
    pid: consumed.pid,
    command: consumed.command.to_owned(),
    exit_code,
    stopped_by,
  })
}

fn validate_consumed(data: &Value) -> anyhow::Result<BashConsumedNotice<'_>> {
  let Some(pid) = data
    .get("pid")
    .and_then(Value::as_u64)
    .and_then(|pid| u32::try_from(pid).ok())
    .filter(|pid| *pid > 0)
  else {
    return Err(::core::convert::Into::into(anyhow::anyhow!(
      "bash.completed pid must be a positive integer"
    )));
  };
  let Some(command) = data
    .get("command")
    .and_then(Value::as_str)
    .filter(|command| !command.is_empty())
  else {
    return Err(::core::convert::Into::into(anyhow::anyhow!(
      "bash.completed command must be a non-empty string"
    )));
  };
  Ok(BashConsumedNotice { pid, command })
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod pending_tests {
  use super::*;
  use crate::durable_test_support::created_worker;
  use serde_json::json;

  fn completion() -> JobSettled {
    JobSettled::Bash {
      pid: 7,
      command: "work".to_owned(),
      exit_code: 0,
      stopped_by: None,
    }
  }

  #[tokio::test]
  async fn only_committed_notices_evict_the_oldest_history() {
    let notices = HeadlessWakes::default().notices;
    for id in 0..NOTICE_HISTORY_LIMIT {
      notices
        .begin_submission(completion(), id.to_string())
        .await
        .commit();
    }
    let cancelled = notices
      .begin_submission(completion(), "cancelled".to_owned())
      .await;
    let snapshot = notices.pending.lock();
    tokio::pin!(snapshot);
    assert!(futures::poll!(&mut snapshot).is_pending());
    drop(cancelled);
    let restored = snapshot.await;
    assert_eq!(restored.len(), NOTICE_HISTORY_LIMIT);
    assert_eq!(restored[0].request_id, "0");
    drop(restored);
    notices
      .begin_submission(completion(), NOTICE_HISTORY_LIMIT.to_string())
      .await
      .commit();
    let pending = notices.pending.lock().await;
    assert!(pending
      .iter()
      .map(|entry| entry.request_id.as_str())
      .eq((1..=NOTICE_HISTORY_LIMIT).map(|id| id.to_string())));
  }

  #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
  async fn a_read_waiting_behind_delivery_cancels_the_parked_notice() -> anyhow::Result<()> {
    let (_dir, worker) = created_worker("notice-race", json!([])).await;
    let paused = worker
      .dispatch(
        "acquire_session_input_pause",
        &json!({"activeSessionId":"notice-race", "leaseKey":"key", "clientId":"owner"}),
      )
      .await;
    assert!(paused.success, "{paused:?}");
    let hosted = worker.ready_session()?;
    let notices = JobNotices::new(&worker, &hosted.binding);
    let history = notices.pending.lock().await;
    let delivery = tokio::task::unconstrained(notices.deliver(completion()));
    let read = notices.withdraw(BashConsumedNotice {
      pid: 7,
      command: "work",
    });
    tokio::pin!(delivery, read);
    assert!(futures::poll!(&mut delivery).is_pending());
    drop(history);
    assert!(notices.pending.try_lock().is_err());
    assert_eq!(lock_core(&worker.core).held, Vec::new());
    assert!(futures::poll!(&mut read).is_pending());
    tokio::try_join!(delivery, read)?;
    assert_eq!(lock_core(&worker.core).held, Vec::new());
    assert!(notices.pending.lock().await.is_empty());
    Ok(())
  }
}
