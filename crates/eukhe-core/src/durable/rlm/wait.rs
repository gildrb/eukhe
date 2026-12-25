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

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Ask {
  pub(crate) named: Option<Vec<String>>,
  pub(crate) local: Vec<Target>,
  pub(crate) timeout_secs: Option<u64>,
}

pub(crate) enum Ended {
  Job(Job),
  Local(usize),
  Message,
  TimedOut,
  Cancelled,
}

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

#[derive(Default)]
pub(crate) struct Waits {
  open: Arc<Mutex<HashMap<String, Arc<Events>>>>,
}

impl Waits {
  fn open(&self) -> std::sync::MutexGuard<'_, HashMap<String, Arc<Events>>> {
    self.open.lock().unwrap_or_else(PoisonError::into_inner)
  }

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

/// # Errors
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

pub(super) async fn wait_registered(
  runtime: &RlmRuntime,
  conversation: ConversationId,
  ask: Ask,
  registered: Registered,
  abort: impl Future<Output = ()>,
) -> Result<Ended, WaitError> {
  let deps = &runtime.deps;
  let (mode, jobs) = if let Some(ids) = &ask.named {
    (
      Targets::Named,
      ids
        .iter()
        .map(|job| find_job(runtime, job).ok_or_else(|| WaitError::UnknownJob(job.clone())))
        .collect::<Result<Vec<Job>, WaitError>>()?,
    )
  } else {
    (Targets::Any, deps.jobs.agent_jobs())
  };
  let watching = Watching::new(jobs, deps.job_settled.clone());
  let length = Duration::from_secs(wait_any::timeout_secs(ask.timeout_secs));
  let deadline = tokio::time::Instant::now() + length;
  let mut pulse = deps.jobs.pulse();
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
    let children = if mode == Targets::Any {
      running_children(runtime, conversation).await
    } else {
      0
    };
    let message = deps.jobs.queued_input(conversation) || deps.jobs.notice_in_admission();
    targets.extend(watching.jobs.iter().map(Job::target));
    targets.extend(std::iter::repeat_n(Target::Running, children));
    let signals = Signals {
      cancelled: cancelled || aborted,
      late: tokio::time::Instant::now() >= deadline,
    };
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
        return Ok(if let Some(at) = index.checked_sub(local_count) {
          {
            // Running children are never taken: past the
            // handles only the jobs are ever ready.
            let job = &watching.jobs[at];
            let _taken = job.take();
            Ended::Job(job.clone())
          }
        } else {
          Ended::Local(index)
        });
      }
      Pick::Nothing => return Err(WaitError::Nothing),
      Pick::Capped => return Ok(Ended::TimedOut),
      Pick::Cancelled => return Ok(Ended::Cancelled),
      Pick::Wait => {}
    }
    tokio::select! {
        changed = pulse.changed() => aborted |= changed.is_err(),
        () = registered.events.notify.notified() => {}
        () = tokio::time::sleep_until(deadline) => {}
        () = &mut abort, if !aborted => aborted = true,
    }
  }
}

async fn running_children(runtime: &RlmRuntime, conversation: ConversationId) -> usize {
  let Some(harness) = runtime.deps.harness.get() else {
    return 0;
  };
  crate::durable::children::unsettled_children(&harness, conversation, &super::background())
    .await
    .map_or_else(
      |error| {
        tracing::debug!(%error, "jobs.wait could not read the subagents");
        0
      },
      |children| children.count,
    )
}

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

pub(crate) fn ended_json(ended: &Ended) -> Value {
  match ended {
    Ended::Job(job) => json!({ "end": "job", "job": job_json(job) }),
    Ended::Local(index) => json!({ "end": "local", "index": index }),
    Ended::Message => json!({ "end": "message" }),
    Ended::TimedOut => json!({ "end": "timeout" }),
    Ended::Cancelled => json!({ "end": "cancelled" }),
  }
}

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
    Ended::Local(_) | Ended::Cancelled => format!("{note}\nNone: the wait was cancelled."),
  }
}

/// # Errors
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
  let named = match target_arg.filter(|value| *value != "None") {
    Some(value) => Some(targets(value)?),
    None => None,
  };
  Some(Ask {
    named,
    local: Vec::new(),
    timeout_secs,
  })
}

fn keyword_value(after_name: &str) -> Option<&str> {
  let value = after_name.trim_start().strip_prefix('=')?;
  Some(value.trim())
}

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
      ']' | ')' => {
        depth = depth.checked_sub(1)?;
      }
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

fn targets(value: &str) -> Option<Vec<String>> {
  let inner = value
    .strip_prefix('[')
    .and_then(|rest| rest.strip_suffix(']'))
    .or_else(|| {
      value
        .strip_prefix('(')
        .and_then(|rest| rest.strip_suffix(')'))
    });
  let ids = if let Some(inner) = inner {
    split_top(inner)?
      .map(string)
      .collect::<Option<Vec<String>>>()?
  } else {
    vec![string(value)?]
  };
  (!ids.is_empty()).then_some(ids)
}

fn string(value: &str) -> Option<String> {
  let quote = value.chars().next().filter(|ch| matches!(ch, '\'' | '"'))?;
  let body = value
    .strip_prefix(quote)
    .and_then(|body| body.strip_suffix(quote))?;
  (!body.is_empty() && !body.contains(['\\', '\'', '"'])).then(|| body.to_owned())
}

fn seconds(value: &str) -> Option<u64> {
  let secs = value.parse::<f64>().ok()?;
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
#[path = "wait_tests.rs"]
mod tests;
