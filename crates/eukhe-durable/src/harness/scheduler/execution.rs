use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use eukhe_chord::json::JsonValue;
use futures::future::{BoxFuture, Shared};

use crate::harness::types::{Agent, RegistrySnapshot};
use crate::session::{SessionError, SessionResult, TransactionScope, Tx};
use crate::tasks::{AnyTask, NextTaskState, RunningTask, TaskRuntimeBackend};
use crate::types::{AnyTaskRecord, JoinPolicy, TaskId, TaskOutcomeError, TaskStatus};

use super::invocation::{Invocation, InvocationMode};
use super::life::{self, OwnedWork};
use super::mirror::{checkpoint_of, with_state, Queued};
use super::ownership::{is_live, parent_of, Node, Overlay, Walk};
use super::reservation::{can_reserve, wait_members, Reservation};
use super::runtime::InvocationRuntime;
use super::state::State;
use super::{Inner, SchedulerOutcome};

pub(super) type AgentResolution = Shared<BoxFuture<'static, SessionResult<Arc<Agent>>>>;

const ABORT_GRACE: Duration = Duration::from_secs(3);

pub(super) struct Phase {
  state: Mutex<PhaseState>,
}

struct PhaseState {
  snapshot: RegistrySnapshot,
  task: AnyTask,
  reported: Option<ReportedTask>,
  agent: Option<AgentResolution>,
}

struct ReportedTask {
  task: Option<AnyTask>,
}

impl Phase {
  pub(super) fn new(snapshot: RegistrySnapshot, task: AnyTask) -> Self {
    Self {
      state: Mutex::new(PhaseState {
        snapshot,
        task,
        reported: None,
        agent: None,
      }),
    }
  }

  fn lock(&self) -> MutexGuard<'_, PhaseState> {
    self.state.lock().unwrap_or_else(PoisonError::into_inner)
  }

  pub(super) fn snapshot(&self) -> RegistrySnapshot {
    self.lock().snapshot.clone()
  }

  pub(super) fn task(&self) -> AnyTask {
    self.lock().task.clone()
  }

  pub(super) fn agent(
    &self,
    start: impl FnOnce(&RegistrySnapshot) -> AgentResolution,
  ) -> AgentResolution {
    let mut state = self.lock();
    if let Some(agent) = &state.agent {
      return agent.clone();
    }
    let agent = start(&state.snapshot);
    state.agent = Some(agent.clone());
    agent
  }

  fn reset_agent(&self) {
    self.lock().agent = None;
  }
}

struct PhaseResult {
  checkpoint: JsonValue,
  failure: Option<SessionError>,
}

pub(super) enum Decision {
  Continue,
  End,
  Fault(SessionError),
}

#[derive(Clone, Debug, thiserror::Error)]
#[error("{message}")]
pub struct DefinitionKept {
  message: String,
  cause: &'static str,
}

impl DefinitionKept {
  #[must_use]
  pub fn cause(&self) -> &'static str {
    self.cause
  }
}

struct Finish {
  inner: Arc<Inner>,
  invocation: Arc<Invocation>,
}

impl Drop for Finish {
  fn drop(&mut self) {
    self.inner.end(&self.invocation);
    self.invocation.finish();
    self.inner.kick();
  }
}

impl Inner {
  pub(super) fn start(&self, reservation: Reservation) {
    let inner = self.arc();
    tokio::spawn(async move {
      let _finish = Finish {
        inner: Arc::clone(&inner),
        invocation: Arc::clone(&reservation.invocation),
      };
      match reservation.invocation.mode {
        InvocationMode::Run => inner.run(reservation).await,
        InvocationMode::Abort => inner.run_abort(reservation).await,
      }
    });
  }

  async fn run(self: &Arc<Self>, reservation: Reservation) {
    let Reservation {
      invocation,
      task,
      snapshot,
    } = reservation;
    let phase = Arc::new(Phase::new(snapshot, task));
    let runtime: Arc<dyn TaskRuntimeBackend> = Arc::new(InvocationRuntime::new(
      Arc::clone(self),
      Arc::clone(&invocation),
      Arc::clone(&phase),
    ));
    let mut previous: Option<PhaseResult> = None;
    loop {
      let decide = {
        let inner = Arc::clone(self);
        let phase = Arc::clone(&phase);
        let previous = previous.take();
        move |tx: &Tx, current: &AnyTaskRecord| inner.decide(tx, current, previous.as_ref(), &phase)
      };
      let current = self.step(&invocation, decide).await;
      let Some(current) = current else {
        return;
      };
      if self.closing() {
        return;
      }
      let checkpoint = checkpoint_of(&current);
      phase.reset_agent();
      let Some(running) = RunningTask::from_record(current) else {
        return;
      };
      let handled = phase.task().definition().run_phase(
        running,
        Arc::clone(&runtime),
        invocation.context.clone(),
      );
      tokio::pin!(handled);
      let signal = invocation.signal();
      let handled = tokio::select! {
          biased;
          handled = &mut handled => handled,
          reason = signal.cancelled() => {
              match tokio::time::timeout(ABORT_GRACE, &mut handled).await {
                  Ok(handled) => handled,
                  Err(_elapsed) => Err(SessionError::Aborted(reason)),
              }
          }
      };
      previous = Some(PhaseResult {
        checkpoint,
        failure: handled.err(),
      });
    }
  }

  fn decide(
    &self,
    tx: &Tx,
    current: &AnyTaskRecord,
    previous: Option<&PhaseResult>,
    phase: &Phase,
  ) -> SessionResult<Decision> {
    if current.abort_requested || self.defer_for_cascade(current) {
      return Ok(Decision::End);
    }
    let Some(previous) = previous else {
      return Ok(Decision::Continue);
    };
    if let Some(error) = &previous.failure {
      return Ok(Decision::Fault(error.clone()));
    }
    if current.state.checkpoint() == Some(&previous.checkpoint) {
      let phase_name = template_string(previous.checkpoint.get("phase"));
      let message = format!(
        "Task {} phase {phase_name} returned without durable progress",
        current.kind
      );
      return Ok(Decision::Fault(SessionError::error(message)));
    }
    let snapshot = self.registry.snapshot();
    let next = snapshot.task(&current.kind).cloned();
    let task = {
      let mut state = phase.lock();
      state.snapshot = snapshot;
      state.task.clone()
    };
    if same_task(Some(&task), next.as_ref()) {
      return Ok(Decision::Continue);
    }
    if next.as_ref().is_some_and(|next| can_reserve(next, current)) {
      tx.set_task(with_state(current, life::requeue(current)?))?;
      return Ok(Decision::End);
    }
    let cause = if next.is_none() {
      "missing_task"
    } else {
      "incompatible_task"
    };
    {
      let mut state = phase.lock();
      if state
        .reported
        .as_ref()
        .is_some_and(|reported| same_task(reported.task.as_ref(), next.as_ref()))
      {
        return Ok(Decision::Continue);
      }
      state.reported = Some(ReportedTask { task: next });
    }
    self.report(SessionError::other(DefinitionKept {
      message: format!(
        "Task {} keeps running under its old {} definition",
        current.id, current.kind
      ),
      cause,
    }));
    Ok(Decision::Continue)
  }

  async fn run_abort(self: &Arc<Self>, reservation: Reservation) {
    let Reservation {
      invocation,
      task,
      snapshot,
    } = reservation;
    let current = self.lock().running(invocation.task_id);
    let Some(current) = current.and_then(RunningTask::from_record) else {
      return;
    };
    let phase = Arc::new(Phase::new(snapshot, task.clone()));
    let runtime: Arc<dyn TaskRuntimeBackend> = Arc::new(InvocationRuntime::new(
      Arc::clone(self),
      Arc::clone(&invocation),
      phase,
    ));
    let failure = task
      .definition()
      .run_abort(current, runtime, invocation.context.clone())
      .await
      .err();
    let message = format!(
      "Abort handler of task {} returned without a terminal outcome",
      invocation.task_id
    );
    self
      .step(&invocation, move |_, _| {
        Ok(Decision::Fault(
          failure.unwrap_or_else(|| SessionError::error(message)),
        ))
      })
      .await;
  }

  async fn step<D>(
    self: &Arc<Self>,
    invocation: &Arc<Invocation>,
    decide: D,
  ) -> Option<AnyTaskRecord>
  where
    D: FnOnce(&Tx, &AnyTaskRecord) -> SessionResult<Decision> + Send + 'static,
  {
    let inner = Arc::clone(self);
    let ending = Arc::clone(invocation);
    let result = self
      .session
      .commit_with(
        move |tx| async move {
          let current = inner.lock().running(ending.task_id);
          let Some(current) = current else {
            inner.end(&ending);
            return Ok(None);
          };
          let decision = decide(&tx, &current)?;
          let fault = match decision {
            Decision::Continue => return Ok(Some(current)),
            Decision::End => None,
            Decision::Fault(error) => Some(error),
          };
          inner.end(&ending);
          if let Some(error) = fault {
            let error = TaskOutcomeError {
              message: error.to_string(),
              detail: None,
            };
            inner
              .terminate(&tx, &current, SchedulerOutcome::Faulted { error })
              .await?;
          }
          Ok(None)
        },
        &self.context,
        TransactionScope::default(),
      )
      .await;
    match result {
      Ok(current) => current,
      Err(error) => {
        self.end(invocation);
        self.fail_session(error);
        None
      }
    }
  }

  pub(super) fn end(&self, invocation: &Arc<Invocation>) {
    if !invocation.mark_ended() {
      return;
    }
    {
      let mut state = self.lock();
      if state
        .invocations
        .get(&invocation.task_id)
        .is_some_and(|registered| Arc::ptr_eq(registered, invocation))
      {
        state.invocations.remove(&invocation.task_id);
        if state.live.contains_key(&invocation.task_id) {
          state.runnable.insert(invocation.task_id);
        }
      }
    }
    invocation.stop_watches();
    invocation
      .controller
      .abort(Some(Arc::new(invocation.ended_error())));
  }

  pub(super) async fn commit_state(
    &self,
    tx: &Tx,
    invocation: &Invocation,
    current: &AnyTaskRecord,
    next: NextTaskState,
  ) -> SessionResult<()> {
    let owned = match &next {
      NextTaskState::Running { .. } => OwnedWork::Gone,
      NextTaskState::Waiting { on, policy, .. } => {
        self
          .validate_wait(tx, invocation, current, on, *policy)
          .await?;
        OwnedWork::Gone
      }
      NextTaskState::Terminal { .. } => {
        let overlay = Overlay::of(tx);
        self.load_scopes(Queued::Skip).await?;
        for record in overlay.tasks.values() {
          self.load_chain(parent_of(record), Some(&overlay)).await?;
        }
        self.lock().owned_work(
          current.id,
          Walk {
            overlay: Some(&overlay),
            ..Walk::default()
          },
        )
      }
    };
    tx.set_task(with_state(
      current,
      life::commit(current, &next.into_state(), owned)?,
    ))
  }

  async fn validate_wait(
    &self,
    tx: &Tx,
    invocation: &Invocation,
    current: &AnyTaskRecord,
    on: &[TaskId],
    policy: JoinPolicy,
  ) -> SessionResult<()> {
    if invocation.mode == InvocationMode::Abort {
      return Err(SessionError::error(format!(
        "Abort handler of task {} cannot wait",
        current.id
      )));
    }
    let overlay = Overlay::of(tx);
    let mut targets = Vec::new();
    for id in on {
      let staged = {
        let state = self.lock();
        state
          .candidate(*id, Some(&overlay))
          .map(|member| (member.owner, is_live(member)))
      };
      let member = match staged {
        Some(member) => Some(member),
        None => self
          .storage
          .task(*id, &self.context)
          .await?
          .map(|member| (member.owner, is_live(&member))),
      };
      let Some((owner, live)) = member else {
        return Err(SessionError::error(format!("Task {id} does not exist")));
      };
      let child = owner == Some(current.id);
      if policy == JoinPolicy::FailFast && !child {
        return Err(SessionError::error(format!(
          "Task {} can wait failFast only on tasks it owns; {id} is not one",
          current.id
        )));
      }
      if live && !child {
        targets.push(*id);
      }
    }
    if targets.is_empty() {
      return Ok(());
    }
    self.load_scopes(Queued::Skip).await?;
    let cycle = self.lock().wait_cycle(current.id, &targets, &overlay);
    let Some(cycle) = cycle else {
      return Ok(());
    };
    let path = std::iter::once(current.id)
      .chain(cycle.iter().copied())
      .map(|id| id.to_string())
      .collect::<Vec<_>>()
      .join(" -> ");
    Err(SessionError::error(format!(
      "Task {} cannot wait on {}: {path} is a wait cycle",
      current.id, cycle[0]
    )))
  }
}

impl State {
  fn running(&self, id: TaskId) -> Option<AnyTaskRecord> {
    self
      .live
      .get(&id)
      .filter(|record| !self.closing && record.state.status() == TaskStatus::Running)
      .cloned()
  }

  fn wait_cycle(&self, task: TaskId, on: &[TaskId], overlay: &Overlay) -> Option<Vec<TaskId>> {
    let mut from: HashMap<TaskId, Option<TaskId>> = HashMap::new();
    let mut walked: HashSet<TaskId> = HashSet::new();
    let mut pending: Vec<TaskId> = Vec::new();
    let reach = |from: &mut HashMap<TaskId, Option<TaskId>>,
                 pending: &mut Vec<TaskId>,
                 id: TaskId,
                 via: Option<TaskId>| {
      if let Entry::Vacant(vacant) = from.entry(id) {
        vacant.insert(via);
        pending.push(id);
      }
    };
    for id in on {
      reach(&mut from, &mut pending, *id, None);
    }
    while let Some(id) = pending.pop() {
      if id == task {
        let mut steps = vec![id];
        let mut at = id;
        while let Some(Some(previous)) = from.get(&at) {
          steps.push(*previous);
          at = *previous;
        }
        steps.reverse();
        return Some(steps);
      }
      let Some(record) = self
        .candidate(id, Some(overlay))
        .filter(|record| is_live(record))
      else {
        continue;
      };
      if !record.abort_requested {
        for member in wait_members(record) {
          reach(&mut from, &mut pending, *member, Some(id));
        }
      }
      if !walked.insert(id) {
        continue;
      }
      let mut found = Vec::new();
      {
        let enter = |below: TaskId| !walked.contains(&below);
        let walk = Walk {
          overlay: Some(overlay),
          enter: Some(&enter),
          ..Walk::default()
        };
        for reached in self.live_below(Node::Task(id), walk) {
          found.push(reached.id);
          reach(&mut from, &mut pending, reached.id, Some(id));
        }
      }
      walked.extend(found);
    }
    None
  }
}

fn same_task(left: Option<&AnyTask>, right: Option<&AnyTask>) -> bool {
  match (left, right) {
    (None, None) => true,
    (Some(left), Some(right)) => AnyTask::ptr_eq(left, right),
    (None, Some(_)) | (Some(_), None) => false,
  }
}

fn template_string(value: Option<&JsonValue>) -> String {
  match value {
    None => "undefined".to_owned(),
    Some(JsonValue::String(text)) => text.to_string(),
    Some(JsonValue::Object(_)) => "[object Object]".to_owned(),
    Some(JsonValue::Array(items)) => items
      .iter()
      .map(|item| match item {
        JsonValue::Null => String::new(),
        other => template_string(Some(other)),
      })
      .collect::<Vec<_>>()
      .join(","),
    Some(other @ (JsonValue::Null | JsonValue::Bool(_) | JsonValue::Number(_))) => {
      other.to_string()
    }
  }
}
