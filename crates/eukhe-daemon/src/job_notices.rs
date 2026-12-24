use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError, Weak};

use eukhe_bend::rules::job_notice::{self, Notice, Stopper};
use eukhe_chord::context::BACKGROUND_CONTEXT;
use eukhe_core::durable::jobs::NoticeAdmission;
use eukhe_core::durable::messages::create_job_settled_message;
use eukhe_core::durable::{EukheSession, SessionConfig, SessionStorage};
use eukhe_durable::harness::types::WhenBusy;
use eukhe_types::input_origin::InputOrigin;
use eukhe_types::job::{BashStopper, JobSettled};
use serde::Deserialize;
use serde_json::Value;
use tokio::sync::futures::Notified;
use tokio::sync::Notify;

use eukhe_core::kernel::shared::{host_handler, HostRequestHandlers};

use crate::agent_message_ingest::{withdraw_queued, WithdrawnLane};
use crate::worker::{
  lock_core, submit_input, InputRequest, RunAdmission, SessionCore, SessionSlot, Worker,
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

#[derive(Clone)]
enum WakeTarget {
  Worker {
    session: SessionSlot,
    core: Arc<Mutex<SessionCore>>,
  },
  Headless(Arc<OnceLock<Weak<EukheSession>>>),
}

#[derive(Default)]
struct InFlight {
  count: AtomicUsize,
  changed: Notify,
}

struct Admitting(Arc<InFlight>);

impl Admitting {
  fn start(in_flight: &Arc<InFlight>) -> Self {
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
  pending: Arc<Mutex<Vec<PendingNotice>>>,
  in_flight: Arc<InFlight>,
}

impl JobNotices {
  pub(crate) fn new(session: SessionSlot, core: Arc<Mutex<SessionCore>>) -> Self {
    Self::with_target(WakeTarget::Worker { session, core })
  }

  fn with_target(target: WakeTarget) -> Self {
    Self {
      target,
      pending: Arc::default(),
      in_flight: Arc::default(),
    }
  }

  fn pending(&self) -> std::sync::MutexGuard<'_, Vec<PendingNotice>> {
    self.pending.lock().unwrap_or_else(PoisonError::into_inner)
  }

  pub(crate) fn in_flight(&self) -> usize {
    self.in_flight.count.load(Ordering::SeqCst)
  }

  pub(crate) fn changed(&self) -> Notified<'_> {
    self.in_flight.changed.notified()
  }

  fn sink(&self) -> eukhe_core::durable::JobSettledSink {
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
      custom_row: Some(crate::session_custom::custom_row_value(&row)),
      when_busy: WhenBusy::Steer,
      request_id: Some(request_id.clone()),
      origin: InputOrigin::Report { report },
    };
    match &self.target {
      WakeTarget::Worker { session, core } => {
        {
          let core = lock_core(core);
          if !core.created || core.shutdown_requested {
            return Ok(());
          }
        }
        let Some(hosted) = session.get() else {
          return Ok(());
        };
        let admission = RunAdmission::enter(core).await;
        submit_input(&hosted.main()?, &request, &admission, &BACKGROUND_CONTEXT).await?;
        drop(admission);
      }
      WakeTarget::Headless(slot) => {
        let Some(session) = slot.get().and_then(Weak::upgrade) else {
          return Ok(());
        };
        session
          .main()
          .submit(request.draft()?, &BACKGROUND_CONTEXT)
          .await?;
      }
    }
    match settled {
      JobSettled::Bash { pid, command, .. } => self.pending().push(PendingNotice {
        request_id,
        pid,
        command,
      }),
      JobSettled::Cell { .. } | JobSettled::Shell { .. } => {}
    }
    Ok(())
  }

  async fn withdraw(&self, notice: BashConsumedNotice<'_>) -> anyhow::Result<()> {
    let (harness, main) = match &self.target {
      WakeTarget::Worker { session, .. } => {
        let Some(hosted) = session.get() else {
          return Ok(());
        };
        (hosted.harness().clone(), hosted.main()?)
      }
      WakeTarget::Headless(slot) => {
        let Some(session) = slot.get().and_then(Weak::upgrade) else {
          return Ok(());
        };
        (session.harness().clone(), session.main())
      }
    };
    let candidates: Vec<String> = self
      .pending()
      .iter()
      .filter(|pending| pending.pid == notice.pid && pending.command == notice.command)
      .map(|pending| pending.request_id.clone())
      .collect();
    for request_id in candidates {
      let row_id = format!("{request_id}:row");
      let withdrawn = withdraw_queued(&harness, &main, |queued| {
        queued == request_id.as_str() || queued == row_id.as_str()
      })
      .await?;
      self
        .pending()
        .retain(|pending| pending.request_id != request_id);
      if withdrawn
        .iter()
        .any(|item| item.lane != WithdrawnLane::Write)
      {
        break;
      }
    }
    Ok(())
  }
}

impl Worker {
  pub(crate) fn wire_session_host(&self, config: &mut SessionConfig) -> JobNotices {
    let storage_dir = match &config.storage {
      SessionStorage::Jsonl { dir, .. } => Some(dir.clone()),
      SessionStorage::Memory => None,
    };
    config.cron = Some(self.kernel_cron_wiring(
      &config.session_id,
      storage_dir.as_deref(),
      &config.cwd.to_string_lossy(),
    ));
    let notices = JobNotices::new(self.session.clone(), Arc::clone(&self.core));
    let handlers = config
      .extra_host_handlers
      .get_or_insert_with(HostRequestHandlers::default);
    notices.register(handlers);
    self.register_agent_messaging(handlers);
    config.job_settled = Some(notices.sink());
    notices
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
    self.notices.in_flight()
  }

  pub fn changed(&self) -> Notified<'_> {
    self.notices.changed()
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
  let exit_code = data
    .get("exitCode")
    .and_then(Value::as_i64)
    .ok_or_else(|| anyhow::anyhow!("bash.completed exitCode must be an integer"))?;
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
  let pid = data
    .get("pid")
    .and_then(Value::as_u64)
    .and_then(|pid| u32::try_from(pid).ok())
    .filter(|pid| *pid > 0)
    .ok_or_else(|| anyhow::anyhow!("bash.completed pid must be a positive integer"))?;
  let command = data
    .get("command")
    .and_then(Value::as_str)
    .filter(|command| !command.is_empty())
    .ok_or_else(|| anyhow::anyhow!("bash.completed command must be a non-empty string"))?;
  Ok(BashConsumedNotice { pid, command })
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::durable_test_support::{created_worker, wait_busy, worker_inbox, worker_rows};
  use serde_json::json;

  const SESSION: &str = "notice-session";
  const NOTICE: &str =
        "[bash-done pid:4321 exit:0]\n\nResume your work using the result below.\n\nCommand: \"sleep 1\"";

  fn completion() -> JobSettled {
    JobSettled::Bash {
      pid: 4321,
      command: "sleep 1".to_owned(),
      exit_code: 0,
      stopped_by: None,
    }
  }

  fn consumed() -> BashConsumedNotice<'static> {
    BashConsumedNotice {
      pid: 4321,
      command: "sleep 1",
    }
  }

  #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
  async fn a_queued_notice_is_withdrawn_by_its_read() {
    let (_dir, worker) =
      created_worker(SESSION, json!([{ "text": "held", "delayMs": 600_000 }])).await;
    let prompt = worker
      .dispatch(
        "prompt",
        &json!({ "activeSessionId": SESSION, "message": "work" }),
      )
      .await;
    assert!(prompt.success, "{prompt:?}");
    wait_busy(&worker, true).await;
    let notices = JobNotices::new(worker.session.clone(), Arc::clone(&worker.core));
    notices.deliver(completion()).await.expect("first notice");
    notices.deliver(completion()).await.expect("second notice");
    let queued = |count: usize| vec![("steer".to_owned(), NOTICE.to_owned()); count];
    assert_eq!(worker_inbox(&worker).await, queued(2));

    notices
      .withdraw(BashConsumedNotice {
        pid: 4321,
        command: "other",
      })
      .await
      .expect("foreign read");
    assert_eq!(worker_inbox(&worker).await, queued(2));
    notices.withdraw(consumed()).await.expect("read");
    assert_eq!(
      worker_inbox(&worker).await,
      queued(1),
      "one read, one notice"
    );
    let aborted = worker
      .dispatch("abort", &json!({ "activeSessionId": SESSION }))
      .await;
    assert!(aborted.success, "{aborted:?}");
  }

  #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
  async fn an_idle_session_wakes_on_the_notice() {
    let (_dir, worker) = created_worker(SESSION, json!(["woken"])).await;
    let notices = JobNotices::new(worker.session.clone(), Arc::clone(&worker.core));
    notices.deliver(completion()).await.expect("notice");
    let waited = worker
      .dispatch("wait_for_idle", &json!({ "activeSessionId": SESSION }))
      .await;
    assert!(waited.success, "{waited:?}");
    let rows = worker_rows(&worker, "eukhe.custom").await;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["customType"], json!("async_bash_completion"));
    assert_eq!(
      rows[0]["details"],
      json!({ "pid": 4321, "command": "sleep 1", "exitCode": 0 })
    );
    let users = worker_rows(&worker, "pi.user").await;
    assert_eq!(users.len(), 0, "the notice row is the input's entry");
    let answers = worker_rows(&worker, "pi.assistant").await;
    assert_eq!(answers.len(), 1);
  }

  #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
  async fn an_agent_stopped_command_does_not_wake_an_idle_session() {
    let (_dir, worker) = created_worker(SESSION, json!(["repeated report"])).await;
    let notices = JobNotices::new(worker.session.clone(), Arc::clone(&worker.core));
    notices
      .deliver(JobSettled::Bash {
        pid: 4321,
        command: "npm run dev".to_owned(),
        exit_code: -15,
        stopped_by: Some(BashStopper::Agent),
      })
      .await
      .expect("notice");
    let waited = worker
      .dispatch("wait_for_idle", &json!({ "activeSessionId": SESSION }))
      .await;
    assert!(waited.success, "{waited:?}");
    assert_eq!(
      (
        worker_rows(&worker, "eukhe.custom").await,
        worker_rows(&worker, "pi.assistant").await,
        worker_inbox(&worker).await,
      ),
      (Vec::new(), Vec::new(), Vec::new())
    );
  }

  #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
  async fn an_agent_stopped_command_never_steers_a_busy_turn() {
    let (_dir, worker) =
      created_worker(SESSION, json!([{ "text": "held", "delayMs": 600_000 }])).await;
    let prompt = worker
      .dispatch(
        "prompt",
        &json!({ "activeSessionId": SESSION, "message": "work" }),
      )
      .await;
    assert!(prompt.success, "{prompt:?}");
    wait_busy(&worker, true).await;
    let notices = JobNotices::new(worker.session.clone(), Arc::clone(&worker.core));
    notices
      .deliver(JobSettled::Bash {
        pid: 4321,
        command: "npm run dev".to_owned(),
        exit_code: -15,
        stopped_by: Some(BashStopper::Agent),
      })
      .await
      .expect("notice");
    assert_eq!(worker_inbox(&worker).await, Vec::new());
    let aborted = worker
      .dispatch("abort", &json!({ "activeSessionId": SESSION }))
      .await;
    assert!(aborted.success, "{aborted:?}");
  }

  #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
  async fn an_externally_stopped_command_steers_a_busy_turn() {
    let (_dir, worker) =
      created_worker(SESSION, json!([{ "text": "held", "delayMs": 600_000 }])).await;
    let prompt = worker
      .dispatch(
        "prompt",
        &json!({ "activeSessionId": SESSION, "message": "work" }),
      )
      .await;
    assert!(prompt.success, "{prompt:?}");
    wait_busy(&worker, true).await;
    let notices = JobNotices::new(worker.session.clone(), Arc::clone(&worker.core));
    for stopper in [BashStopper::User, BashStopper::Interrupt] {
      notices
        .deliver(JobSettled::Bash {
          pid: 4321,
          command: "npm run dev".to_owned(),
          exit_code: -15,
          stopped_by: Some(stopper),
        })
        .await
        .expect("notice");
    }
    let steer = |by: &str| {
      (
                "steer".to_owned(),
                format!(
                    "[bash-done pid:4321 exit:-15 stopped-by:{by}]\n\nResume your work using the result below.\n\nCommand: \"npm run dev\""
                ),
            )
    };
    assert_eq!(
      worker_inbox(&worker).await,
      vec![steer("user"), steer("interrupt")]
    );
    let aborted = worker
      .dispatch("abort", &json!({ "activeSessionId": SESSION }))
      .await;
    assert!(aborted.success, "{aborted:?}");
  }

  #[test]
  fn completion_validation_matches_the_ts_contract() {
    assert!(validate_completion(&serde_json::json!({
        "pid": 4321,
        "command": "sleep 1",
        "exitCode": 0,
    }))
    .is_ok());
    assert_eq!(
      validate_completion(&serde_json::json!({
          "pid": 4321,
          "command": "sleep 30",
          "exitCode": -15,
          "stoppedBy": "agent",
      }))
      .expect("a stopped completion"),
      JobSettled::Bash {
        pid: 4321,
        command: "sleep 30".to_owned(),
        exit_code: -15,
        stopped_by: Some(BashStopper::Agent),
      }
    );
    assert!(validate_completion(&serde_json::json!({
        "pid": 4321,
        "command": "sleep 30",
        "exitCode": -15,
        "stoppedBy": "someone",
    }))
    .is_err());
    assert!(validate_completion(&serde_json::json!({
        "pid": 0,
        "command": "sleep 1",
        "exitCode": 0,
    }))
    .is_err());
    assert!(validate_completion(&serde_json::json!({
        "pid": 4321,
        "command": "",
        "exitCode": 0,
    }))
    .is_err());
    assert!(validate_completion(&serde_json::json!({
        "pid": 4321,
        "command": "sleep 1",
        "exitCode": "0",
    }))
    .is_err());
  }
}
