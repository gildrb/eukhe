use std::future::Future;
use std::sync::{Arc, Mutex, PoisonError};

use eukhe_bend::rules::task_life::Mark;
use eukhe_chord::json::copy_json;

use crate::harness::types::{
  RegistrySnapshot, SchedulingState, TaskBlockedReason, TaskInspection, TaskInspectionState,
};
use crate::session::{SessionError, SessionResult, TransactionScope};
use crate::tasks::{AnyTask, Migrated};
use crate::types::{AnyTaskRecord, TaskId, TaskState, TaskStatus};

use super::invocation::{Invocation, InvocationMode};
use super::life;
use super::mirror::{checkpoint_of, with_state, Queued};
use super::ownership::{parent_of, Node, Walk};
use super::state::{FailedMigration, State};
use super::{Inner, SchedulerOutcome, TaskScheduler};

pub(super) struct Resolution {
  task: AnyTask,
  migrated: Option<AnyTaskRecord>,
}

enum Fit {
  Task {
    task: AnyTask,
    migrates: bool,
  },
  Blocked {
    reason: TaskBlockedReason,
    error: Option<SessionError>,
  },
}

pub(super) struct Reservation {
  pub(super) invocation: Arc<Invocation>,
  pub(super) task: AnyTask,
  pub(super) snapshot: RegistrySnapshot,
}

#[derive(Clone, Debug)]
pub(crate) struct SchedulerInspection {
  pub(crate) scheduling: SchedulingState,
  pub(crate) tasks: Vec<TaskInspection>,
}

impl TaskScheduler {
  /// # Errors
  pub(crate) async fn inspect(
    &self,
    snapshot: &RegistrySnapshot,
  ) -> SessionResult<SchedulerInspection> {
    self.inner.load_scopes(Queued::Skip).await?;
    let state = self.inner.lock();
    let tasks = state
      .live
      .values()
      .map(|record| TaskInspection {
        record: record.clone(),
        state: inspect_task(&state, record, snapshot),
      })
      .collect();
    let scheduling = if state.closing {
      SchedulingState::Closing
    } else if state.enabled {
      SchedulingState::Running
    } else {
      SchedulingState::Paused
    };
    Ok(SchedulerInspection { scheduling, tasks })
  }
}

fn inspect_task(
  state: &State,
  record: &AnyTaskRecord,
  snapshot: &RegistrySnapshot,
) -> TaskInspectionState {
  if let Some(busy) = state.busy(record) {
    return busy;
  }
  let on: Vec<_> = state.waiting_on(record).collect();
  if !on.is_empty() {
    return TaskInspectionState::Waiting { on };
  }
  match fit(state, record, snapshot.task(&record.kind)) {
    Fit::Blocked { reason, error } => TaskInspectionState::Blocked { reason, error },
    Fit::Task { task, migrates } => {
      if migrates && !task.definition().has_migrate() {
        return TaskInspectionState::Blocked {
          reason: TaskBlockedReason::MigrationFailed,
          error: Some(missing_migration(record, &task)),
        };
      }
      TaskInspectionState::Ready { migrates }
    }
  }
}

impl State {
  fn busy(&self, record: &AnyTaskRecord) -> Option<TaskInspectionState> {
    if self.invocations.contains_key(&record.id) {
      return Some(TaskInspectionState::Running);
    }
    (record.state.status() == TaskStatus::Completing).then_some(TaskInspectionState::Completing)
  }

  fn waiting_on<'a>(&'a self, record: &'a AnyTaskRecord) -> impl Iterator<Item = TaskId> + 'a {
    let (owned, on): (_, &[TaskId]) = if record.abort_requested {
      (
        Some(self.live_below(Node::Task(record.id), Walk::default())),
        &[],
      )
    } else {
      (None, wait_members(record))
    };
    let children = owned.into_iter().flatten().map(|task| task.id);
    children.chain(on.iter().copied().filter(|id| self.live.contains_key(id)))
  }
}

pub(super) fn wait_members(record: &AnyTaskRecord) -> &[TaskId] {
  if let TaskState::Waiting { on, .. } = &record.state {
    on
  } else {
    &[]
  }
}

fn fit(state: &State, record: &AnyTaskRecord, task: Option<&AnyTask>) -> Fit {
  let Some(task) = task else {
    return Fit::Blocked {
      reason: TaskBlockedReason::MissingTask,
      error: None,
    };
  };
  let version = task.version();
  if version == record.version {
    return Fit::Task {
      task: task.clone(),
      migrates: false,
    };
  }
  if version < record.version {
    return Fit::Blocked {
      reason: TaskBlockedReason::TaskTooOld,
      error: None,
    };
  }
  if let Some(failed) = state.failed_migrations.get(&record.id) {
    if AnyTask::ptr_eq(&failed.task, task) {
      return Fit::Blocked {
        reason: TaskBlockedReason::MigrationFailed,
        error: Some(failed.error.clone()),
      };
    }
  }
  Fit::Task {
    task: task.clone(),
    migrates: true,
  }
}

fn missing_migration(record: &AnyTaskRecord, task: &AnyTask) -> SessionError {
  SessionError::error(format!(
    "Task {} version {} has no migration from {}",
    record.kind,
    task.version(),
    record.version
  ))
}

pub(super) fn can_reserve(task: &AnyTask, record: &AnyTaskRecord) -> bool {
  task.version() == record.version
    || (task.version() > record.version && task.definition().has_migrate())
}

impl Inner {
  pub(super) fn defer_for_cascade(&self, record: &AnyTaskRecord) -> bool {
    if record.background || !self.lock().below_cancelled(parent_of(record)) {
      return false;
    }
    self.lock().cascade_pending = true;
    self.schedule_reconcile();
    true
  }

  pub(super) fn kick(&self) {
    {
      let mut state = self.lock();
      state.dirty = true;
      if state.draining || !state.enabled || state.closing {
        return;
      }
      state.draining = true;
      state.dirty = false;
    }
    let first = self.reserve();
    tokio::spawn(self.arc().drain(first));
  }

  async fn drain<F>(self: Arc<Self>, first: F)
  where
    F: Future<Output = SessionResult<Vec<Reservation>>> + Send,
  {
    let result: SessionResult<()> = async {
      let mut reservations = first.await?;
      loop {
        for reservation in reservations {
          self.start(reservation);
        }
        {
          let mut state = self.lock();
          if !(state.dirty && state.enabled && !state.closing) {
            return Ok(());
          }
          state.dirty = false;
        }
        reservations = self.reserve().await?;
      }
    }
    .await;
    if let Err(error) = result {
      self.fail_session(error);
    }
    let dirty = {
      let mut state = self.lock();
      state.draining = false;
      state.dirty
    };
    if dirty {
      self.kick();
    }
  }

  #[expect(
    clippy::too_many_lines,
    reason = "one TS method: the reservation commit and its bookkeeping share state"
  )]
  fn reserve(&self) -> impl Future<Output = SessionResult<Vec<Reservation>>> + Send + 'static {
    let reservations: Arc<Mutex<Vec<Reservation>>> = Arc::default();
    let abandoned: Arc<Mutex<Vec<TaskId>>> = Arc::default();
    let inner = self.arc();
    let staged = Arc::clone(&reservations);
    let staged_abandoned = Arc::clone(&abandoned);
    let committed = self.session.commit_with(
      move |tx| async move {
        {
          let state = inner.lock();
          if !state.enabled || state.closing {
            return Ok(());
          }
          if !state.abandoned.is_empty() {
            for id in &state.abandoned {
              if let Some(marked) = state
                .live
                .get(id)
                .and_then(|record| life::marked(record, Mark::Restart))
              {
                tx.set_task(marked)?;
              }
            }
            *staged_abandoned
              .lock()
              .unwrap_or_else(PoisonError::into_inner) = state.abandoned.iter().copied().collect();
            return Ok(());
          }
        }
        inner.load_scopes(Queued::Skip).await?;
        let candidates: Vec<TaskId> = inner.lock().runnable.iter().copied().collect();
        let mut snapshot: Option<RegistrySnapshot> = None;
        for id in candidates {
          let record = {
            let mut state = inner.lock();
            let ready = state.live.get(&id).filter(|record| {
              state.busy(record).is_none() && state.waiting_on(record).next().is_none()
            });
            let Some(record) = ready.cloned() else {
              state.runnable.shift_remove(&id);
              continue;
            };
            record
          };
          let mode = if record.abort_requested {
            InvocationMode::Abort
          } else {
            InvocationMode::Run
          };
          if mode == InvocationMode::Run && inner.defer_for_cascade(&record) {
            continue;
          }
          let snapshot = snapshot
            .get_or_insert_with(|| inner.registry.snapshot())
            .clone();
          match inner.resolve(&record, &snapshot) {
            Err(reason) => {
              if mode == InvocationMode::Abort && record.abort_reason.is_none() {
                let reason = reason.as_str().to_owned();
                inner
                  .terminate(&tx, &record, SchedulerOutcome::Orphaned { reason })
                  .await?;
              }
            }
            Ok(Resolution { task, migrated }) => {
              let resolved = migrated.as_ref().unwrap_or(&record);
              let running = life::reserve(resolved)?;
              if migrated.is_some() || running.status() != record.state.status() {
                tx.set_task(with_state(resolved, running))?;
              }
              inner.lock().runnable.shift_remove(&id);
              let invocation = inner.create_invocation(&record, mode);
              staged
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(Reservation {
                  invocation,
                  task,
                  snapshot,
                });
            }
          }
        }
        Ok(())
      },
      &self.context,
      TransactionScope::default(),
    );
    let inner = self.arc();
    async move {
      let result = committed.await;
      let reservations =
        std::mem::take(&mut *reservations.lock().unwrap_or_else(PoisonError::into_inner));
      if let Err(error) = result {
        for reservation in &reservations {
          let invocation = &reservation.invocation;
          {
            let mut state = inner.lock();
            if state
              .invocations
              .get(&invocation.task_id)
              .is_some_and(|registered| Arc::ptr_eq(registered, invocation))
            {
              state.invocations.remove(&invocation.task_id);
            }
            state.runnable.insert(invocation.task_id);
          }
          invocation.finish();
        }
        return Err(error);
      }
      let abandoned =
        std::mem::take(&mut *abandoned.lock().unwrap_or_else(PoisonError::into_inner));
      if !abandoned.is_empty() {
        let mut state = inner.lock();
        for id in &abandoned {
          state.abandoned.shift_remove(id);
        }
        state.dirty = true;
      }
      Ok(reservations)
    }
  }

  pub(super) fn resolve(
    &self,
    record: &AnyTaskRecord,
    snapshot: &RegistrySnapshot,
  ) -> Result<Resolution, TaskBlockedReason> {
    let fitted = {
      let state = self.lock();
      fit(&state, record, snapshot.task(&record.kind))
    };
    let task = match fitted {
      Fit::Blocked { reason, .. } => return Err(reason),
      Fit::Task {
        task,
        migrates: false,
      } => {
        return Ok(Resolution {
          task,
          migrated: None,
        });
      }
      Fit::Task {
        task,
        migrates: true,
      } => task,
    };
    let checkpoint = checkpoint_of(record);
    let migrated = task
      .definition()
      .migrate(&record.input, &checkpoint, record.version)
      .unwrap_or_else(|| Err(missing_migration(record, &task)));
    match migrated {
      Ok(Migrated { input, checkpoint }) => {
        let mut migrated = record.clone();
        migrated.version = task.version();
        migrated.input = copy_json(&input);
        match &mut migrated.state {
          TaskState::Pending { checkpoint: stored }
          | TaskState::Running { checkpoint: stored }
          | TaskState::Waiting {
            checkpoint: stored, ..
          } => *stored = copy_json(&checkpoint),
          TaskState::Completing { .. } | TaskState::Terminal { .. } => {}
        }
        Ok(Resolution {
          task,
          migrated: Some(migrated),
        })
      }
      Err(error) => {
        self.lock().failed_migrations.insert(
          record.id,
          FailedMigration {
            task,
            error: error.clone(),
          },
        );
        self.report(error);
        Err(TaskBlockedReason::MigrationFailed)
      }
    }
  }

  fn create_invocation(&self, record: &AnyTaskRecord, mode: InvocationMode) -> Arc<Invocation> {
    let invocation = Arc::new(Invocation::new(
      record.id,
      record.conversation_id,
      mode,
      &self.context,
    ));
    self
      .lock()
      .invocations
      .insert(record.id, Arc::clone(&invocation));
    invocation
  }
}
