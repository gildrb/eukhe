mod delivery;
#[cfg(test)]
mod tests;
mod tree;

use std::collections::{HashMap, HashSet, VecDeque};
use std::future::Future;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::task::Poll;
use std::time::{Duration, Instant};

use eukhe_bend::rules::wait_any::Target;
use eukhe_bend::wire::{Reader, WireError, Writer, NAT_MAX};
use eukhe_bend::{Entry, Stepper};
use eukhe_durable::harness::Truncation;
use eukhe_durable::session::SessionResult;
use eukhe_durable::types::{
  CommitChange, CommitPublication, ConversationId, EntryId, InputSubmission, Seq, SubmissionId,
  SubmissionState,
};
use eukhe_types::job::JobId;
use eukhe_types::platform::kill_point::kill_point;
use tokio::sync::{mpsc, watch};

use crate::durable::HarnessCell;

pub use delivery::{JobResult, NoticeAdmission};
use tree::JobEnded;
pub use tree::{
  install, running_jobs_section, stop_orphans, Orphans, JOB_DOC_KIND, JOB_RECORD_FAILED_CUSTOM_TYPE,
};

const ENDED_HISTORY: usize = 16;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JobKind {
  Cell,
  UserBash,
  Shell,
}

impl JobKind {
  #[must_use]
  pub fn name(self) -> &'static str {
    match self {
      Self::Cell => "cell",
      Self::UserBash => "bash",
      Self::Shell => "shell",
    }
  }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JobEnd {
  Exited(i64),
  Killed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JobState {
  Live {
    kept: u64,
    dropped: u64,
  },
  Ended {
    kept: u64,
    dropped: u64,
    end: JobEnd,
  },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JobEvent {
  Output(u64),
  Exited(i64),
  Killed,
}

impl JobState {
  pub const START: Self = Self::Live {
    kept: 0,
    dropped: 0,
  };

  #[must_use]
  pub fn step(self, cap: Option<u64>, event: JobEvent) -> (Self, Option<JobEnd>) {
    let mut request = Writer::new();
    request.nat(NAT_MAX);
    request.optional(cap.map(|cap| cap.min(NAT_MAX)), Writer::nat);
    match self {
      Self::Live { kept, dropped } => {
        request.tag(0).nat(kept).nat(dropped);
      }
      Self::Ended { kept, dropped, end } => {
        request.tag(1).nat(kept).nat(dropped);
        put_end(&mut request, end);
      }
    }
    match event {
      JobEvent::Output(bytes) => {
        request.tag(0).nat(bytes.min(NAT_MAX));
      }
      JobEvent::Exited(code) => {
        let (hi, lo) = code_words(code);
        request.tag(1).u32(hi).u32(lo);
      }
      JobEvent::Killed => {
        request.tag(2);
      }
    }
    Entry::Job.evaluate(&mut request, |reply| {
      let tag = reply.tag_of(2, "a job")?;
      let kept = reply.nat()?;
      let dropped = reply.nat()?;
      let next = if tag == 0 {
        Self::Live { kept, dropped }
      } else {
        Self::Ended {
          kept,
          dropped,
          end: get_end(reply)?,
        }
      };
      // The ends the event reported: none, or its one end.
      let end = if let 0 = reply.tag_of(2, "at most one job end")? {
        None
      } else {
        Some(get_end(reply)?)
      };
      Ok((next, end))
    })
  }

  #[must_use]
  pub fn is_live(self) -> bool {
    matches!(self, Self::Live { .. })
  }
}

fn code_words(code: i64) -> (u32, u32) {
  let bits = u64::from_ne_bytes(code.to_ne_bytes());
  ((bits >> 32) as u32, bits as u32)
}

fn put_end(request: &mut Writer, end: JobEnd) {
  match end {
    JobEnd::Exited(code) => {
      let (hi, lo) = code_words(code);
      request.tag(0).u32(hi).u32(lo);
    }
    JobEnd::Killed => {
      request.tag(1);
    }
  }
}

fn get_end(reply: &mut Reader<'_>) -> Result<JobEnd, WireError> {
  Ok(match reply.tag_of(2, "a job end")? {
    0 => {
      let hi = reply.u32()?;
      let lo = reply.u32()?;
      JobEnd::Exited(i64::from_ne_bytes(
        ((u64::from(hi) << 32) | u64::from(lo)).to_ne_bytes(),
      ))
    }
    _ => JobEnd::Killed,
  })
}

fn put_commit(request: &mut Writer, commit: Option<Seq>) {
  request.optional(commit.map(Seq::get), Writer::nat);
}

fn rewind_kills(target: Option<Seq>, jobs: &[Job]) -> Result<Vec<bool>, eukhe_bend::Error> {
  let mut request = Writer::new();
  put_commit(&mut request, target);
  request.count(jobs.len());
  for job in jobs {
    request.bool(job.is_running());
    put_commit(&mut request, job.inner.after);
  }
  Entry::JobRewind.query(&mut request, |reply| {
    if reply.count()? != jobs.len() {
      return Err(WireError::Malformed {
        at: 0,
        expected: "one kill per job",
      });
    }
    jobs
      .iter()
      .map(|_| reply.bool())
      .collect::<Result<Vec<_>, _>>()
  })
}

pub type KillSwitch = Box<dyn Fn(&Job) + Send + Sync>;

#[must_use = "a recorded job is started with `JobTable::start`"]
pub struct StartRecord {
  id: JobId,
  kind: JobKind,
  label: String,
}

pub struct JobSpec {
  pub truncation: Truncation,
  pub written: u64,
  pub kill: KillSwitch,
}

struct JobInner {
  id: JobId,
  kind: JobKind,
  label: String,
  started: Instant,
  after: Option<Seq>,
  cap: Option<u64>,
  state: watch::Sender<JobState>,
  kill: KillSwitch,
  records: mpsc::UnboundedSender<JobEnded>,
  slot: Mutex<delivery::Slot>,
  pulse: Arc<watch::Sender<u64>>,
  admitting: Arc<AtomicUsize>,
}

#[derive(Clone)]
pub struct Job {
  inner: Arc<JobInner>,
}

impl Job {
  #[must_use]
  pub fn id(&self) -> &JobId {
    &self.inner.id
  }

  #[must_use]
  pub fn kind(&self) -> JobKind {
    self.inner.kind
  }

  #[must_use]
  pub fn label(&self) -> &str {
    &self.inner.label
  }

  #[must_use]
  pub fn elapsed(&self) -> Duration {
    self.inner.started.elapsed()
  }

  #[must_use]
  pub fn started_at_ms(&self) -> u64 {
    let started = std::time::SystemTime::now()
      .checked_sub(self.elapsed())
      .unwrap_or(std::time::UNIX_EPOCH);
    started
      .duration_since(std::time::UNIX_EPOCH)
      .map_or(0, |since| {
        u64::try_from(since.as_millis()).unwrap_or(u64::MAX)
      })
  }

  #[must_use]
  pub fn state(&self) -> JobState {
    *self.inner.state.borrow()
  }

  #[must_use]
  pub fn is_running(&self) -> bool {
    self.state().is_live()
  }

  pub fn record(&self, event: JobEvent) {
    let mut ended = None;
    self.inner.state.send_if_modified(|state| {
      let (next, end) = state.step(self.inner.cap, event);
      ended = end;
      let changed = next != *state;
      *state = next;
      changed
    });
    if let Some(end) = ended {
      let _ = self.inner.records.send(JobEnded {
        id: self.inner.id.clone(),
        kind: self.inner.kind,
        label: self.inner.label.clone(),
        end,
      });
      self.pulse();
    }
  }

  fn pulse(&self) {
    self
      .inner
      .pulse
      .send_modify(|beat| *beat = beat.wrapping_add(1));
  }

  pub fn kill(&self) {
    if self.is_running() {
      (self.inner.kill)(self);
    }
  }

  pub async fn ended(&self) -> JobEnd {
    let mut state = self.inner.state.subscribe();
    match state
      .wait_for(|state| !state.is_live())
      .await
      .map(|state| *state)
    {
      Ok(JobState::Ended { end, .. }) => end,
      Ok(JobState::Live { .. }) | Err(_) => std::future::pending().await,
    }
  }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wait<T> {
  Settled(T),
  Detached,
}

const TICK: u32 = 0;

const END: u32 = 1;

pub async fn wait_until<F: Future>(deadline: tokio::time::Instant, end: F) -> Wait<F::Output> {
  let mut value = None;
  let opened = Stepper::open_with(
    Entry::JobWait,
    |writer| {
      writer.nat(1);
    },
    read_turn,
  );
  let (mut core, first) = eukhe_bend::expect_core(Entry::JobWait, opened);
  if let Some(waited) = turn(first, &mut value) {
    return waited;
  }
  let mut timer = std::pin::pin!(tokio::time::sleep_until(deadline));
  let mut end = std::pin::pin!(end);
  let mut fired = false;
  std::future::poll_fn(|cx| {
    if !fired && (tokio::time::Instant::now() >= deadline || timer.as_mut().poll(cx).is_ready()) {
      fired = true;
      if let Some(waited) = send(&mut core, TICK, &mut value) {
        return Poll::Ready(waited);
      }
    }
    if value.is_none() {
      if let Poll::Ready(ended) = end.as_mut().poll(cx) {
        value = Some(ended);
        if let Some(waited) = send(&mut core, END, &mut value) {
          return Poll::Ready(waited);
        }
      }
    }
    Poll::Pending
  })
  .await
}

fn send<T>(core: &mut Stepper, event: u32, value: &mut Option<T>) -> Option<Wait<T>> {
  let next = core.decide(
    |writer| {
      writer.tag(event);
    },
    read_turn,
  );
  turn(next, value)
}

fn read_turn(reply: &mut Reader<'_>) -> Result<u32, WireError> {
  reply.tag_of(3, "a turn of a wait")
}

fn turn<T>(turn: u32, value: &mut Option<T>) -> Option<Wait<T>> {
  match turn {
    0 => None,
    1 => {
      let ended = value.take().ok_or(WireError::Malformed {
        at: 0,
        expected: "a settle after the end came",
      });
      Some(Wait::Settled(eukhe_bend::expect_core(
        Entry::JobWait,
        ended,
      )))
    }
    2.. => Some(Wait::Detached),
  }
}

#[derive(Default)]
struct EntryOrder {
  last: Option<Seq>,
  commits: HashMap<EntryId, Seq>,
}

pub struct JobTable {
  jobs: Mutex<VecDeque<Job>>,
  entries: Mutex<EntryOrder>,
  records: mpsc::UnboundedSender<JobEnded>,
  queue: Mutex<Option<mpsc::UnboundedReceiver<JobEnded>>>,
  harness: HarnessCell,
  recorded: Mutex<HashSet<JobId>>,
  pulse: Arc<watch::Sender<u64>>,
  queued: Mutex<HashMap<SubmissionId, ConversationId>>,
  admitting: Arc<AtomicUsize>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
  mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl JobTable {
  #[must_use]
  pub fn new(harness: HarnessCell) -> Self {
    let (records, queue) = mpsc::unbounded_channel();
    Self {
      jobs: Mutex::new(VecDeque::new()),
      entries: Mutex::default(),
      records,
      queue: Mutex::new(Some(queue)),
      harness,
      recorded: Mutex::default(),
      pulse: Arc::new(watch::channel(0).0),
      queued: Mutex::default(),
      admitting: Arc::default(),
    }
  }

  /// # Errors
  #[tracing::instrument(skip_all, fields(job = %id))]
  pub async fn record_start(
    &self,
    id: JobId,
    kind: JobKind,
    label: String,
  ) -> SessionResult<StartRecord> {
    let harness = self.harness.require()?;
    lock(&self.recorded).insert(id.clone());
    tree::commit_start(&harness, &id, kind, &label).await?;
    kill_point("job", "intended");
    kill_point("job", "started");
    Ok(StartRecord { id, kind, label })
  }

  fn recorded(&self, id: &JobId) -> bool {
    lock(&self.recorded).contains(id)
  }

  pub fn start(&self, record: StartRecord, spec: JobSpec) -> Job {
    let StartRecord { id, kind, label } = record;
    let JobSpec {
      truncation,
      written,
      kill,
    } = spec;
    let cap = truncation
      .max_bytes()
      .map(|cap| u64::try_from(cap).unwrap_or(u64::MAX));
    let (state, _) = watch::channel(JobState::START);
    let job = Job {
      inner: Arc::new(JobInner {
        id,
        kind,
        label,
        started: Instant::now(),
        after: lock(&self.entries).last,
        cap,
        state,
        kill,
        records: self.records.clone(),
        slot: Mutex::default(),
        pulse: Arc::clone(&self.pulse),
        admitting: Arc::clone(&self.admitting),
      }),
    };
    job.record(JobEvent::Output(written));
    let mut jobs = lock(&self.jobs);
    while jobs.len() >= ENDED_HISTORY {
      let Some(oldest_ended) = jobs
        .iter()
        .position(|job| !job.is_running() && job.target() != Target::Ready)
      else {
        break;
      };
      jobs.remove(oldest_ended);
    }
    jobs.push_back(job.clone());
    drop(jobs);
    job.pulse();
    job
  }

  #[must_use]
  pub fn get(&self, id: &str) -> Option<Job> {
    lock(&self.jobs)
      .iter()
      .find(|job| job.id().as_str() == id)
      .cloned()
  }

  #[must_use]
  pub fn jobs(&self) -> Vec<Job> {
    lock(&self.jobs).iter().cloned().collect()
  }

  #[must_use]
  pub fn agent_jobs(&self) -> Vec<Job> {
    lock(&self.jobs)
      .iter()
      .filter(|job| !matches!(job.kind(), JobKind::UserBash))
      .cloned()
      .collect()
  }

  #[must_use]
  pub fn pending_work(&self) -> bool {
    self
      .agent_jobs()
      .iter()
      .any(|job| job.is_running() || job.target() == Target::Ready)
  }

  #[must_use]
  pub fn queued_input(&self, conversation: ConversationId) -> bool {
    lock(&self.queued)
      .values()
      .any(|queued| *queued == conversation)
  }

  #[must_use]
  pub fn notice_in_admission(&self) -> bool {
    self.admitting.load(Ordering::SeqCst) > 0
  }

  #[must_use]
  pub fn pulse(&self) -> watch::Receiver<u64> {
    self.pulse.subscribe()
  }

  pub fn rewind_to(&self, target: Option<EntryId>) -> Vec<Job> {
    let target = target.and_then(|entry| lock(&self.entries).commits.get(&entry).copied());
    let jobs = self.jobs();
    let kills = eukhe_bend::expect_core(Entry::JobRewind, rewind_kills(target, &jobs));
    jobs
      .into_iter()
      .zip(kills)
      .filter_map(|(job, kill)| kill.then_some(job))
      .inspect(Job::kill)
      .collect()
  }

  pub(super) fn observe(&self, publication: &CommitPublication) {
    let mut moved = false;
    {
      let mut entries = lock(&self.entries);
      let mut queued = lock(&self.queued);
      for change in &publication.changes {
        match change {
          CommitChange::Entry(record) => {
            entries.commits.insert(record.id, publication.seq);
            entries.last = Some(publication.seq);
          }
          CommitChange::Submission(record) => {
            moved |= match &record.state {
              SubmissionState::Input(InputSubmission::Queued) => {
                queued.insert(record.id, record.conversation_id).is_none()
              }
              SubmissionState::Input(
                InputSubmission::Placed { .. }
                | InputSubmission::Done { .. }
                | InputSubmission::Unanswered { .. },
              )
              | SubmissionState::Write(_) => queued.remove(&record.id).is_some(),
            };
          }
          CommitChange::Conversation(_) | CommitChange::Task(_) | CommitChange::Document(_) => {}
        }
      }
    }
    if moved {
      self.pulse.send_modify(|beat| *beat = beat.wrapping_add(1));
    }
  }

  fn take_queue(&self) -> Option<mpsc::UnboundedReceiver<JobEnded>> {
    lock(&self.queue).take()
  }
}
