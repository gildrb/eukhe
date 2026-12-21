//! `jobs.wait`: the agent's one blocking wait on its own work. It ends with
//! the first of the agent's work that settles: a detached cell or `bash`
//! tool script of the session ([`crate::durable::jobs`]), a `bash()` handle
//! of the calling kernel (the kernel reports it), or an input queued for
//! the conversation (a user steer, a peer's message, a subagent's report,
//! a job notice), which follows the wait's result. Running subagents count
//! as work, so a wait with them running is no refusal; their reports end
//! it. With nothing running and nothing ready it is refused; it lasts what
//! the caller asked, at most 30 minutes, and the user's abort ends it.
//!
//! The compiled Bend core decides each poll. A queued input comes first:
//! the agent tree's next action (`bend/agent_tree.bend`, T10) reads it
//! before any settled work. The rest of the poll and the cap come from
//! `bend/wait_any.bend` (entry `wait_any`; `laws/wait_any.bend`). The wait
//! watches the jobs it waits on, so a job settling meanwhile keeps its
//! result for the wait instead of its notice; the result it takes is
//! delivered once ([`crate::durable::jobs::JobResult`]), and the ones it
//! leaves go to the notice when it ends.
//!
//! A cell whose whole code is one `await jobs.wait(...)` with literal
//! arguments runs here, without the kernel, while a detached cell holds
//! the kernel ([`served`]): a wait needs nothing of the namespace.

use std::collections::HashMap;
use std::future::Future;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use eukhe_bend::rules::agent_tree::{self, Action, View};
use eukhe_bend::rules::wait_any::{self, Pick, Signals, Target, Targets};
use eukhe_durable::types::ConversationId;
use serde_json::{json, Value};
use tokio::sync::Notify;

use super::host::optional;
use super::jobs::{find_job, job_id};
use super::RlmRuntime;
use crate::durable::jobs::Job;
use crate::durable::JobSettledSink;

/// Why a wait answers no end.
#[derive(Debug, thiserror::Error)]
pub(crate) enum WaitError {
  #[error(
    "Nothing to wait for: no job, bash() handle, subagent or message of this session is pending"
  )]
  Nothing,
  #[error("jobs.wait: unknown job {0:?}")]
  UnknownJob(String),
  #[error("jobs.wait: {0}")]
  Malformed(&'static str),
}

/// What a wait was asked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Ask {
  /// The job ids the caller named; `None`: all of its work.
  pub(crate) named: Option<Vec<String>>,
  /// The calling kernel's `bash()` handles the wait covers, each settled
  /// or not when the wait began.
  pub(crate) local: Vec<Target>,
  /// The length asked, in seconds; `None`: the cap.
  pub(crate) timeout_secs: Option<u64>,
}

/// How a wait ended.
pub(crate) enum Ended {
  /// A job settled; its result is the job's ([`Job::result`]).
  Job(Job),
  /// The kernel's `bash()` handle at this index settled.
  Local(usize),
  /// An input for the conversation is queued: it follows the result.
  Message,
  /// Its length passed with nothing settled.
  TimedOut,
  /// The user's abort, or the kernel's cancel, ended it.
  Cancelled,
}

/// The events the kernel sends a wait in flight (`jobs.wait_event`): a
/// `bash()` handle of the wait settled, or the cell's wait was cancelled.
#[derive(Default)]
struct Events {
  state: Mutex<EventState>,
  notify: Notify,
}

#[derive(Default)]
struct EventState {
  settled: Vec<usize>,
  cancelled: bool,
}

/// The waits in flight that the kernel named, by their id.
#[derive(Default)]
pub(crate) struct Waits {
  open: Arc<Mutex<HashMap<String, Arc<Events>>>>,
}

impl Waits {
  fn open(&self) -> std::sync::MutexGuard<'_, HashMap<String, Arc<Events>>> {
    self.open.lock().unwrap_or_else(PoisonError::into_inner)
  }

  /// Note one event for the wait `id`; nothing once it ended.
  pub(crate) fn event(&self, id: &str, local: Option<usize>, cancel: bool) {
    let Some(events) = self.open().get(id).cloned() else {
      return;
    };
    {
      let mut state = events.state.lock().unwrap_or_else(PoisonError::into_inner);
      state.settled.extend(local);
      state.cancelled |= cancel;
    }
    events.notify.notify_one();
  }
}

/// A wait's registration under its id, withdrawn when the wait ends.
pub(super) struct Registered {
  open: Arc<Mutex<HashMap<String, Arc<Events>>>>,
  id: Option<String>,
  events: Arc<Events>,
}

impl Registered {
  pub(super) fn new(waits: &Waits, id: Option<String>) -> Self {
    let events = Arc::new(Events::default());
    if let Some(id) = &id {
      waits.open().insert(id.clone(), Arc::clone(&events));
    }
    Self {
      open: Arc::clone(&waits.open),
      id,
      events,
    }
  }

  pub(super) async fn resolve<T>(&self, target: impl Future<Output = T>) -> Option<T> {
    tokio::select! {
      biased;
      () = self.cancelled() => None,
      target = target => Some(target),
    }
  }

  /// Cancellation must also interrupt target resolution, before polling work.
  async fn cancelled(&self) {
    loop {
      let notified = self.events.notify.notified();
      if self
        .events
        .state
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .cancelled
      {
        return;
      }
      notified.await;
    }
  }
}

impl Drop for Registered {
  fn drop(&mut self) {
    if let Some(id) = &self.id {
      let mut open = self.open.lock().unwrap_or_else(PoisonError::into_inner);
      if open
        .get(id)
        .is_some_and(|events| Arc::ptr_eq(events, &self.events))
      {
        open.remove(id);
      }
    }
  }
}

/// The jobs a wait watches, unwatched when it ends however it ends: a
/// result no wait watches any more goes to the notice.
struct Watching {
  jobs: Vec<Job>,
  sink: Option<JobSettledSink>,
}

impl Watching {
  fn new(jobs: Vec<Job>, sink: Option<JobSettledSink>) -> Self {
    for job in &jobs {
      job.watch();
    }
    Self { jobs, sink }
  }
}

impl Drop for Watching {
  fn drop(&mut self) {
    for job in &self.jobs {
      job.unwatch(self.sink.as_ref());
    }
  }
}

/// Wait as `ask` says on the work of `conversation` (the wait `id` the
/// kernel gave it, if any) until the first of it settles, its length
/// passes, or `abort` resolves.
///
/// # Errors
///
/// [`WaitError::Nothing`] with nothing to wait for, [`WaitError::UnknownJob`]
/// for a named job the session does not hold.
#[tracing::instrument(skip_all)]
pub(crate) async fn wait(
  runtime: &RlmRuntime,
  conversation: ConversationId,
  ask: Ask,
  id: Option<String>,
  abort: impl Future<Output = ()>,
) -> Result<Ended, WaitError> {
  let registered = Registered::new(&runtime.waits, id);
  wait_registered(runtime, conversation, ask, registered, abort).await
}

/// Continue a kernel wait whose registration already owns its ingress events.
pub(super) async fn wait_registered(
  runtime: &RlmRuntime,
  conversation: ConversationId,
  ask: Ask,
  registered: Registered,
  abort: impl Future<Output = ()>,
) -> Result<Ended, WaitError> {
  let deps = &runtime.deps;
  let (mode, jobs) = match &ask.named {
    None => (Targets::Any, deps.jobs.agent_jobs()),
    Some(ids) => (
      Targets::Named,
      ids
        .iter()
        .map(|job| find_job(runtime, job).ok_or_else(|| WaitError::UnknownJob(job.clone())))
        .collect::<Result<Vec<Job>, WaitError>>()?,
    ),
  };
  let watching = Watching::new(jobs, deps.job_settled.clone());
  let length = Duration::from_secs(wait_any::timeout_secs(ask.timeout_secs));
  let deadline = tokio::time::Instant::now() + length;
  let mut pulse = deps.jobs.pulse();
  // The local prefix persists across polls. Rebuild only the jobs and children.
  let mut targets = ask.local;
  let local_count = targets.len();
  let mut aborted = false;
  let abort = futures::FutureExt::fuse(abort);
  futures::pin_mut!(abort);
  loop {
    pulse.borrow_and_update();
    targets.truncate(local_count);
    let cancelled = {
      let mut state = registered
        .events
        .state
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
      for index in state.settled.drain(..) {
        if let Some(settled) = targets.get_mut(index) {
          *settled = Target::Ready;
        }
      }
      state.cancelled
    };
    let children = match mode {
      Targets::Any => running_children(runtime, conversation).await,
      Targets::Named => 0,
    };
    // A job's notice handed to the wake and not yet queued is an input
    // on its way: without it a wait polling between the hand-off (the
    // job reads delivered) and the queueing found nothing pending.
    let message = deps.jobs.queued_input(conversation) || deps.jobs.notice_in_admission();
    targets.extend(watching.jobs.iter().map(Job::target));
    targets.extend(std::iter::repeat_n(Target::Running, children));
    let signals = Signals {
      cancelled: cancelled || aborted,
      late: tokio::time::Instant::now() >= deadline,
    };
    // A queued input comes first (T10): the agent tree's next action
    // reads it before any settled work.
    let ready = targets
      .iter()
      .filter(|target| **target == Target::Ready)
      .count();
    if !signals.cancelled
      && agent_tree::next(View {
        message,
        arrived: u64::try_from(ready).unwrap_or(u64::MAX),
        own_work: false,
      }) == Action::ReadMessage
    {
      return Ok(Ended::Message);
    }
    match wait_any::poll(mode, signals, &targets) {
      Pick::Take(index) => {
        return Ok(match index.checked_sub(local_count) {
          None => Ended::Local(index),
          Some(at) => {
            // Running children are never taken: past the
            // handles only the jobs are ever ready.
            let job = &watching.jobs[at];
            let _taken = job.take();
            Ended::Job(job.clone())
          }
        });
      }
      Pick::Nothing => return Err(WaitError::Nothing),
      Pick::Capped => return Ok(Ended::TimedOut),
      Pick::Cancelled => return Ok(Ended::Cancelled),
      Pick::Wait => {}
    }
    tokio::select! {
        // The table went away: the session closed.
        changed = pulse.changed() => aborted |= changed.is_err(),
        () = registered.events.notify.notified() => {}
        () = tokio::time::sleep_until(deadline) => {}
        () = &mut abort, if !aborted => aborted = true,
    }
  }
}

/// How many subagents of `conversation` still owe their run or report;
/// none when the session closed.
async fn running_children(runtime: &RlmRuntime, conversation: ConversationId) -> usize {
  let Some(harness) = runtime.deps.harness.get() else {
    return 0;
  };
  match crate::durable::children::unsettled_children(&harness, conversation, &super::background())
    .await
  {
    Ok(children) => children.count,
    Err(error) => {
      tracing::debug!(%error, "jobs.wait could not read the subagents");
      0
    }
  }
}

/// A job as `jobs.list` and `jobs.wait` answer it: `running` or how it
/// settled, and its output once it did.
pub(crate) fn job_json(job: &Job) -> Value {
  let mut entry = json!({
      "id": job.id().as_str(),
      "kind": job.kind().name(),
      "elapsed_ms": elapsed_ms(job),
      "state": "running",
  });
  if let Some(result) = job.result() {
    entry["state"] = json!(result.status.label());
    entry["output"] = json!(result.output);
  }
  entry
}

fn elapsed_ms(job: &Job) -> u64 {
  u64::try_from(job.elapsed().as_millis()).unwrap_or(u64::MAX)
}

/// The kernel's reply for a wait's end.
pub(crate) fn ended_json(ended: &Ended) -> Value {
  match ended {
    Ended::Job(job) => json!({ "end": "job", "job": job_json(job) }),
    Ended::Local(index) => json!({ "end": "local", "index": index }),
    Ended::Message => json!({ "end": "message" }),
    Ended::TimedOut => json!({ "end": "timeout" }),
    Ended::Cancelled => json!({ "end": "cancelled" }),
  }
}

/// The text a wait served without the kernel settles its call with.
pub(crate) fn served_text(ended: &Ended, holder: &Job) -> String {
  let note = format!(
    "[served without the kernel: job {} still holds it, so this cell ran as the wait alone]",
    holder.id()
  );
  match ended {
    Ended::Job(job) => {
      let result = job.result();
      let result = result.as_ref();
      format!(
        "{note}\nJob {} ({}) {} after {} ms:\n{}",
        job.id(),
        job.kind().name(),
        result.map_or("running", |result| result.status.label()),
        elapsed_ms(job),
        result.map_or("", |result| result.output.as_str())
      )
    }
    Ended::Message => {
      format!(
        "{note}\nA message arrived and ended this wait; it follows this result. Answer or \
                 act on it before waiting again: the jobs keep running and their results arrive on \
                 their own."
      )
    }
    Ended::TimedOut => {
      format!("{note}\nNone: nothing settled before the wait's length passed.")
    }
    // A served wait has no kernel handles; the abort ends the call.
    Ended::Local(_) | Ended::Cancelled => format!("{note}\nNone: the wait was cancelled."),
  }
}

/// The ask of a `jobs.wait` host request: `targets` (null: all work; else
/// the named job ids, none when only kernel handles are named), `local` (the kernel handles: `ready` or `running`),
/// `timeout_s` (null or a non-negative integer).
///
/// # Errors
///
/// [`WaitError::Malformed`] for any other shape.
pub(crate) fn ask_of(data: &Value) -> Result<Ask, WaitError> {
  let named = optional(data.get("targets"), Value::as_array, || {
    WaitError::Malformed("targets must be null or a list")
  })?
  .map(|items| {
    items
      .iter()
      .map(|item| {
        job_id(item).map(str::to_owned).ok_or(WaitError::Malformed(
          "targets must be non-empty job id strings",
        ))
      })
      .collect::<Result<Vec<String>, WaitError>>()
  })
  .transpose()?;
  let local = optional(data.get("local"), Value::as_array, || {
    WaitError::Malformed("local must be a list")
  })?
  .into_iter()
  .flatten()
  .map(|item| match item.as_str() {
    Some("ready") => Ok(Target::Ready),
    Some("running") => Ok(Target::Running),
    Some(_) | None => Err(WaitError::Malformed(
      "local must list \"ready\" or \"running\"",
    )),
  })
  .collect::<Result<Vec<Target>, WaitError>>()?;
  let timeout_secs = optional(data.get("timeout_s"), Value::as_u64, || {
    WaitError::Malformed("timeout_s must be a non-negative integer")
  })?;
  Ok(Ask {
    named,
    local,
    timeout_secs,
  })
}

/// The wait a cell's whole code asks, when it is one `await jobs.wait(...)`
/// (or `rlm.jobs.wait`, optionally inside `print(...)`) whose arguments are
/// literals: a job id string or a list or tuple of them, and `timeout_s=`
/// a number. Blank and comment lines around it are allowed. Anything else
/// (a variable, an assignment, a second statement) needs the kernel.
pub(crate) fn served(code: &str) -> Option<Ask> {
  let mut lines = code
    .lines()
    .map(str::trim)
    .filter(|line| !line.is_empty() && !line.starts_with('#'));
  let line = lines.next()?;
  if lines.next().is_some() {
    return None;
  }
  let call = line
    .strip_prefix("print(")
    .and_then(|inner| inner.strip_suffix(')'))
    .map_or(line, str::trim);
  let call = call.strip_prefix("await")?.trim_start();
  let call = call
    .strip_prefix("rlm.jobs.wait")
    .or_else(|| call.strip_prefix("jobs.wait"))?
    .trim_start();
  let args = call.strip_prefix('(')?.strip_suffix(')')?;
  let mut target_arg = None;
  let mut timeout_secs = None;
  for arg in split_top(args)? {
    if let Some(value) = arg.strip_prefix("timeout_s") {
      timeout_secs = Some(seconds(keyword_value(value)?)?);
      continue;
    }
    if target_arg.is_some() {
      return None;
    }
    target_arg = Some(match arg.strip_prefix("targets") {
      Some(value) => keyword_value(value)?,
      None if timeout_secs.is_none() => arg,
      None => return None,
    });
  }
  let named = match target_arg {
    None | Some("None") => None,
    Some(value) => Some(targets(value)?),
  };
  Some(Ask {
    named,
    local: Vec::new(),
    timeout_secs,
  })
}

fn keyword_value(after_name: &str) -> Option<&str> {
  Some(after_name.trim_start().strip_prefix('=')?.trim())
}

/// Nonempty items split at top-level commas, for both arguments and target
/// lists; `None` when a bracket or quote does not close.
fn split_top(args: &str) -> Option<impl Iterator<Item = &str>> {
  let mut parts = Vec::new();
  let mut depth = 0usize;
  let mut quote: Option<char> = None;
  let mut start = 0;
  for (at, ch) in args.char_indices() {
    if let Some(open) = quote {
      quote = (ch != open).then_some(open);
      continue;
    }
    match ch {
      '\'' | '"' => quote = Some(ch),
      '[' | '(' => depth += 1,
      ']' | ')' => depth = depth.checked_sub(1)?,
      ',' if depth == 0 => {
        parts.push(&args[start..at]);
        start = at + 1;
      }
      _ => {}
    }
  }
  if quote.is_some() || depth != 0 {
    return None;
  }
  parts.push(&args[start..]);
  Some(
    parts
      .into_iter()
      .map(str::trim)
      .filter(|item| !item.is_empty()),
  )
}

/// The named targets: a literal job id string, or a list or tuple of them.
fn targets(value: &str) -> Option<Vec<String>> {
  let inner = value
    .strip_prefix('[')
    .and_then(|rest| rest.strip_suffix(']'))
    .or_else(|| {
      value
        .strip_prefix('(')
        .and_then(|rest| rest.strip_suffix(')'))
    });
  let ids = match inner {
    Some(inner) => split_top(inner)?
      .map(string)
      .collect::<Option<Vec<String>>>()?,
    None => vec![string(value)?],
  };
  (!ids.is_empty()).then_some(ids)
}

/// A quoted string literal without escapes.
fn string(value: &str) -> Option<String> {
  let quote = value.chars().next().filter(|ch| matches!(ch, '\'' | '"'))?;
  let body = value.strip_prefix(quote)?.strip_suffix(quote)?;
  (!body.is_empty() && !body.contains(['\\', '\'', '"'])).then(|| body.to_owned())
}

/// A non-negative number literal as whole seconds, rounded up.
fn seconds(value: &str) -> Option<u64> {
  let secs: f64 = value.parse().ok()?;
  (secs.is_finite() && secs >= 0.0).then(|| {
    #[expect(
      clippy::cast_possible_truncation,
      clippy::cast_sign_loss,
      reason = "a finite non-negative length, rounded up; the core caps it at 30 minutes"
    )]
    let whole = secs.ceil().min(u64::MAX as f64) as u64;
    whole
  })
}

#[cfg(test)]
mod tests {
  use super::super::query::QueryLedger;
  use super::*;

  async fn gated_target_wait(cancel: bool) {
    let fixture = super::super::tests::Fixture::new();
    let session = fixture.open_configured(|_| {}).await;
    let runtime = Arc::new(RlmRuntime {
      deps: Arc::clone(session.deps()),
      kernels: Arc::new(super::super::KernelPool::new(session.deps())),
      queries: QueryLedger::default(),
      waits: Waits::default(),
    });
    let conversation = runtime.deps.harness.root().expect("root").id();
    let (resolving_tx, resolving_rx) = tokio::sync::oneshot::channel();
    let (release_tx, release_rx) = tokio::sync::oneshot::channel();
    let registered = Registered::new(&runtime.waits, Some("early".to_owned()));
    let waiting = {
      let runtime = Arc::clone(&runtime);
      tokio::spawn(async move {
        let target = async move {
          resolving_tx.send(()).expect("target observer");
          release_rx.await.expect("release target");
          conversation
        };
        let Some(conversation) = registered.resolve(target).await else {
          return Ok(Ended::Cancelled);
        };
        wait_registered(
          &runtime,
          conversation,
          Ask {
            named: Some(Vec::new()),
            local: vec![Target::Running],
            timeout_secs: Some(60),
          },
          registered,
          std::future::pending(),
        )
        .await
      })
    };
    let bound = Duration::from_secs(1);
    tokio::time::timeout(bound, resolving_rx)
      .await
      .expect("target began")
      .expect("target");
    runtime.waits.event("early", (!cancel).then_some(0), cancel);
    if !cancel {
      release_tx.send(()).expect("release target");
    }
    // Cancellation must not need target resolution to finish.
    let ended = tokio::time::timeout(bound, waiting)
      .await
      .expect("one early event settles the wait promptly")
      .expect("wait task")
      .expect("wait");
    assert!(matches!(
      (&ended, cancel),
      (Ended::Local(0), false) | (Ended::Cancelled, true)
    ));
    assert!(
      runtime.waits.open().is_empty(),
      "settlement withdrew registration"
    );
    session
      .close(&super::super::background())
      .await
      .expect("close");
  }

  #[tokio::test]
  async fn completion_during_target_resolution_is_retained_without_a_second_event() {
    gated_target_wait(false).await;
  }

  #[tokio::test]
  async fn cancellation_interrupts_gated_target_resolution_and_withdraws_registration() {
    gated_target_wait(true).await;
  }

  #[tokio::test]
  async fn registrations_are_withdrawn_on_unpolled_drop_and_resolution_failure() {
    let waits = Waits::default();
    let registered = Registered::new(&waits, Some("unpolled".to_owned()));
    let unpolled = async move { registered.resolve(std::future::pending::<()>()).await };
    drop(unpolled);
    assert!(waits.open().is_empty());

    let registered = Registered::new(&waits, Some("failed".to_owned()));
    let failed = async move {
      registered
        .resolve(async { Err::<(), _>("target failed") })
        .await
    };
    assert_eq!(failed.await, Some(Err("target failed")));
    assert!(waits.open().is_empty());
  }

  #[tokio::test]
  async fn the_real_host_handler_owns_events_before_its_first_poll_and_cleans_up_every_exit() {
    let fixture = super::super::tests::Fixture::new();
    let session = fixture.open_configured(|_| {}).await;
    let runtime = Arc::new(RlmRuntime {
      deps: Arc::clone(session.deps()),
      kernels: Arc::new(super::super::KernelPool::new(session.deps())),
      queries: QueryLedger::default(),
      waits: Waits::default(),
    });
    super::super::jobs::register(&runtime);
    let handler = runtime
      .deps
      .host_requests
      .get("jobs.wait")
      .expect("wait handler");
    let call = || crate::durable::HostCall {
      data: json!({ "wait_id": "early", "targets": [], "local": ["running"], "timeout_s": 60 }),
      cell_source_code: None,
      call: None,
      signal: None,
    };

    let unpolled = handler(call());
    drop(unpolled);
    assert!(
      runtime.waits.open().is_empty(),
      "never-polled host future owns its guard"
    );

    let waiting = handler(call());
    runtime.waits.event("early", Some(0), false);
    let reply = tokio::time::timeout(Duration::from_secs(1), waiting)
      .await
      .expect("one event before the first poll settles the wait")
      .expect("wait result");
    assert_eq!(reply, json!({ "end": "local", "index": 0 }));
    assert!(runtime.waits.open().is_empty());

    session
      .close(&super::super::background())
      .await
      .expect("close");
    let failed = handler(call())
      .await
      .expect_err("closed session cannot resolve the target");
    assert_eq!(failed.to_string(), "the session is closed");
    assert!(
      runtime.waits.open().is_empty(),
      "target error withdrew registration"
    );
  }

  fn ask(named: Option<&[&str]>, timeout_secs: Option<u64>) -> Ask {
    Ask {
      named: named.map(|ids| ids.iter().map(|id| (*id).to_owned()).collect()),
      local: Vec::new(),
      timeout_secs,
    }
  }

  /// Only a lone wait with literal arguments runs without the kernel.
  #[test]
  fn a_lone_literal_wait_is_served() {
    assert_eq!(
      [
        served("await jobs.wait()"),
        served("# wait\nawait rlm.jobs.wait('cell-1')\n"),
        served("print(await jobs.wait([\"cell-1\", 'shell-2'], timeout_s=90.5))"),
        served("await jobs.wait(targets=('cell-1',))"),
        served("await jobs.wait(None, timeout_s=0)"),
        served("job = await jobs.wait()"),
        served("await jobs.wait(h)"),
        served("await jobs.wait()\nprint(1)"),
        served("await jobs.wait('a\\'b')"),
        served("await jobs.wait(timeout_s=-1)"),
      ],
      [
        Some(ask(None, None)),
        Some(ask(Some(&["cell-1"]), None)),
        Some(ask(Some(&["cell-1", "shell-2"]), Some(91))),
        Some(ask(Some(&["cell-1"]), None)),
        Some(ask(None, Some(0))),
        None,
        None,
        None,
        None,
        None,
      ]
    );
  }
}
