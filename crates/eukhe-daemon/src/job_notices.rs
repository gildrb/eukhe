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

/// The kernel read a finished command's result before its notice
/// delivered (the `bash.consumed` host request): the queued notice is
/// stale and must withdraw (TS `_withdrawAsyncBashCompletionNotice`).
#[derive(Debug, Clone, Copy)]
struct BashConsumedNotice<'a> {
  pid: u32,
  command: &'a str,
}

/// One admitted bash notice a later `bash.consumed` may still withdraw.
struct PendingNotice {
  request_id: String,
  pid: u32,
  command: String,
}

/// Where one session's settle notices are admitted.
#[derive(Clone)]
enum WakeTarget {
  /// A daemon worker's hosted session, admitted through its run gate;
  /// a closed or closing session refuses notices silently.
  Worker {
    session: SessionSlot,
    core: Arc<Mutex<SessionCore>>,
  },
  /// A headless (print/json/RPC) session of this process, bound once it
  /// opened ([`HeadlessWakes::bind`]); a dropped session refuses notices
  /// silently.
  Headless(Arc<OnceLock<Weak<EukheSession>>>),
}

/// The settle notices being admitted right now, shared by every clone of
/// one [`JobNotices`]: a job reads ended only after its notice entered
/// this count, so a quiescence check that reads the running jobs, then
/// this count, then the conversation's idleness never misses a wake.
#[derive(Default)]
struct InFlight {
  count: AtomicUsize,
  changed: Notify,
}

/// One notice being admitted; dropping it leaves the count.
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

/// The job-settled seam of one durable session: where it admits, the bash
/// notices admitted so far (process memory: the kernel that sends the
/// withdrawals dies with the process), and the notices in flight.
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

  /// The settle notices being admitted right now.
  pub(crate) fn in_flight(&self) -> usize {
    self.in_flight.count.load(Ordering::SeqCst)
  }

  /// Resolves after the in-flight count next drops. Enable it before a
  /// check so a drop racing the check still wakes the waiter.
  pub(crate) fn changed(&self) -> Notified<'_> {
    self.in_flight.changed.notified()
  }

  /// The `job_settled` sink: the notice counts as in flight from the
  /// call (before the job reads ended) until its admission is done.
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

  /// Register the validated `bash.completed`/`bash.consumed` handlers
  /// (TS `createAsyncBashCompletionHostHandler` /
  /// `createAsyncBashConsumedHostHandler`).
  pub(crate) fn register(&self, handlers: &mut HostRequestHandlers) {
    let completion = self.clone();
    handlers.register(
      "bash.completed",
      host_handler(move |payload| {
        let notices = completion.clone();
        async move {
          let settled = validate_completion(&payload.data)?;
          // The kernel keeps the command active until this reply.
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

  /// Admit one settled job (TS `bash.completed` ->
  /// `_promptInjectedMessage(message, { streamingBehavior: "steer",
  /// queueIfBusy: true, resumeIfIdle: true })`). A closed or closing
  /// session refuses it silently, like TS `_disposed`. Whether the end
  /// wakes is the compiled core's (`bend/ffi_job_notice.bend`): a
  /// `bash()` command the agent itself stopped (`handle.kill()`) is
  /// dropped, its end no news to the agent, so it neither wakes the
  /// session nor steers its turn. A notice holds a result no call took.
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
      // A cell's or script's output rides its notice; no read
      // withdraws it.
      JobSettled::Cell { .. } | JobSettled::Shell { .. } => {}
    }
    Ok(())
  }

  /// Withdraw one queued notice (TS `bash.consumed` ->
  /// `_withdrawAsyncBashCompletionNotice`): the kernel read the finished
  /// command's result before the notice delivered. One read withdraws
  /// one notice — the front-most still-queued one for this pid and
  /// command (pids are reused across handles).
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
      // A notice queued before inputs carried their row as their entry
      // may still have its row queued as a separate `:row` write.
      let row_id = format!("{request_id}:row");
      let withdrawn = withdraw_queued(&harness, &main, |queued| {
        queued == request_id.as_str() || queued == row_id.as_str()
      })
      .await?;
      // Withdrawn or already placed, the notice is settled either way.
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
  /// Wire this worker's kernel host seams into a session it opens: the
  /// scheduled-jobs cron wiring (`rlm_heartbeat.*`), the job-settled wake
  /// (`bash.completed`/`bash.consumed` and the detached-cell sink), and
  /// the agent messaging bridges (`agent_message.*`/`agent_observe.*`),
  /// merged into the config's extra host handlers. Returns the session's
  /// notices (their in-flight count is part of its quiescence).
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

/// The job-settled wake of one headless (print/json/RPC) session: the
/// same notices a daemon worker admits (a settled detached cell or `bash`
/// tool script, a finished background kernel `bash()` command), admitted
/// straight into the session's main conversation, so an idle session
/// wakes into the turn and a busy one takes the notice at its next
/// boundary.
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
  /// Wire the wake into a session about to open: the `job_settled` sink
  /// and the `bash.completed`/`bash.consumed` host handlers.
  pub fn wire(&self, config: &mut SessionConfig) {
    let handlers = config
      .extra_host_handlers
      .get_or_insert_with(HostRequestHandlers::default);
    self.notices.register(handlers);
    config.job_settled = Some(self.notices.sink());
  }

  /// Admit into `session` from now on (a notice before the bind, or
  /// after the session dropped, is refused silently).
  pub fn bind(&self, session: &Arc<EukheSession>) {
    // A second bind of the same wake keeps the first session: one
    // wake belongs to one open.
    let _first_bind_wins = self.session.set(Arc::downgrade(session));
  }

  /// The settle notices being admitted right now.
  #[must_use]
  pub fn in_flight(&self) -> usize {
    self.notices.in_flight()
  }

  /// Resolves after the in-flight count next drops (see
  /// [`HeadlessWakes::in_flight`]); enable it before a check.
  pub fn changed(&self) -> Notified<'_> {
    self.notices.changed()
  }
}

/// Who stopped a settled job, as the compiled core's notice reads it: a
/// `bash()` command's `stopped_by`; a detached cell or a `bash` tool
/// script carries no stopper.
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

/// TS `createAsyncBashCompletionHostHandler` validation: a positive
/// integer pid, a non-empty string command, an integer exit code, and an
/// optional `stoppedBy` naming who stopped the command.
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

/// TS `createAsyncBashConsumedHostHandler` validation: a positive
/// integer pid and a non-empty string command (pids are reused across
/// handles, so the command disambiguates).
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
#[path = "job_notices_tests.rs"]
mod tests;
