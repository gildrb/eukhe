use std::collections::HashSet;
use std::future::Future;

use eukhe_bend::rules::task_life::{Mark, Member, Row};
use eukhe_chord::context::{await_with_context, Context};
use indexmap::{IndexMap, IndexSet};

use crate::session::{SessionError, SessionResult, TransactionScope, Tx};
use crate::types::{
  AnyTaskRecord, ConversationId, TaskAbortReason, TaskId, TaskOutcome, TaskState, TaskStatus,
};

use super::invocation::InvocationMode;
use super::life::{self, OwnedWork};
use super::mirror::{with_state, Queued};
use super::ownership::{failed_outcome, is_live, Background, Node, Overlay, Scope, TaskNode, Walk};
use super::{Inner, SchedulerOutcome, TaskScheduler};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TaskAbortResult {
  Marked,
  Terminal,
}

impl TaskAbortResult {
  #[must_use]
  pub fn as_str(self) -> &'static str {
    match self {
      Self::Marked => "marked",
      Self::Terminal => "terminal",
    }
  }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ConversationAbortReach {
  Ordinary,
  Background,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ConversationAbortCause {
  Requested,
  Restart,
}

impl TaskScheduler {
  /// # Errors
  pub(crate) fn abort(
    &self,
    id: TaskId,
    cx: &Context,
  ) -> impl Future<Output = SessionResult<TaskAbortResult>> + Send + 'static {
    self.abort_keeping(id, cx, KeepRestart::No)
  }

  pub(crate) fn abort_keeping(
    &self,
    id: TaskId,
    cx: &Context,
    keep_restart: KeepRestart,
  ) -> impl Future<Output = SessionResult<TaskAbortResult>> + Send + 'static {
    let inner = self.inner.arc();
    let committed = self.inner.session.commit_with(
      move |tx| async move {
        let Some(current) = tx.task(id).await? else {
          return Err(SessionError::error(format!("Task {id} does not exist")));
        };
        if matches!(current.state, TaskState::Terminal { .. }) {
          return Ok((TaskAbortResult::Terminal, None));
        }
        let invocation = inner.lock().invocations.get(&id).cloned();
        if keep_restart == KeepRestart::Yes
          && current.abort_reason == Some(TaskAbortReason::Restart)
        {
          return Ok((TaskAbortResult::Marked, None));
        }
        if invocation.is_none() && !matches!(current.state, TaskState::Completing { .. }) {
          inner.load_scopes(Queued::Skip).await?;
          if inner.lock().owned_work(id, Walk::default()) == OwnedWork::Gone {
            let snapshot = inner.registry.snapshot();
            if let Err(reason) = inner.resolve(&current, &snapshot) {
              let reason = reason.as_str().to_owned();
              inner
                .terminate(&tx, &current, SchedulerOutcome::Orphaned { reason })
                .await?;
              return Ok((TaskAbortResult::Marked, None));
            }
          }
        }
        if let Some(marked) = life::marked(&current, Mark::Request) {
          tx.set_task(marked)?;
        }
        let run = invocation.filter(|invocation| invocation.mode == InvocationMode::Run);
        Ok((TaskAbortResult::Marked, run))
      },
      cx,
      TransactionScope::default(),
    );
    let failed = self.inner.session.failed();
    let cx = cx.clone();
    async move {
      let (result, run) = committed.await?;
      if let Some(run) = run {
        let joined = async move {
          tokio::select! {
              biased;
              () = run.done() => Ok(()),
              error = failed => Err(error),
          }
        };
        await_with_context(joined, &cx)
          .await
          .map_err(SessionError::Aborted)??;
      }
      Ok(result)
    }
  }

  /// # Errors
  pub(crate) fn abort_conversation(
    &self,
    conversation_id: ConversationId,
    reach: ConversationAbortReach,
    cause: ConversationAbortCause,
    cx: &Context,
  ) -> impl Future<Output = SessionResult<()>> + Send + 'static {
    let by = match cause {
      ConversationAbortCause::Requested => Mark::Request,
      ConversationAbortCause::Restart => Mark::Restart,
    };
    let background = match reach {
      ConversationAbortReach::Ordinary => Background::Boundary,
      ConversationAbortReach::Background => Background::Cross,
    };
    let inner = self.inner.arc();
    let committed = self.inner.session.commit_with(
      move |tx| async move {
        let queued = inner.load_scopes(Queued::Load).await?;
        let scope = Scope::Conversation(conversation_id);
        let mut reached = Vec::new();
        {
          let state = inner.lock();
          let walk = Walk {
            background,
            ..Walk::default()
          };
          for live in state.live_below(Node::Conversation(conversation_id), walk) {
            reached.push(live.id);
            if let Some(marked) = life::marked(live, by) {
              tx.set_task(marked)?;
            }
          }
        }
        for id in queued {
          let in_scope = inner
            .lock()
            .in_scope(Node::Conversation(id), scope, background)
            == Some(true);
          if in_scope {
            (inner.withdraw_inputs)(tx.clone(), id).await?;
          }
        }
        Ok(reached)
      },
      cx,
      TransactionScope::default(),
    );
    let scheduler = self.clone();
    let cx = cx.clone();
    async move {
      let reached = committed.await?;
      let ended = reached
        .into_iter()
        .map(|id| scheduler.wait_for_task(id, &cx));
      futures::future::try_join_all(ended).await?;
      Ok(())
    }
  }
}

impl Inner {
  pub(super) fn schedule_reconcile(&self) {
    {
      let mut state = self.lock();
      if state.reconcile_scheduled || state.closing {
        return;
      }
      state.reconcile_scheduled = true;
    }
    tokio::spawn(self.arc().reconcile());
  }

  async fn reconcile(self: std::sync::Arc<Self>) {
    let (cascade, checks) = {
      let mut state = self.lock();
      state.reconcile_scheduled = false;
      let cascade = std::mem::take(&mut state.cascade_pending);
      let checks: Vec<TaskId> = state.fail_fast_checks.drain(..).collect();
      (cascade, checks)
    };
    let inner = std::sync::Arc::clone(&self);
    let pass_checks = checks;
    let result = self
      .session
      .commit_with(
        move |tx| async move {
          if inner.closing() {
            return Ok(());
          }
          let queued = inner
            .load_scopes(if cascade { Queued::Load } else { Queued::Skip })
            .await?;
          let mut marks = Marks::default();
          {
            let state = inner.lock();
            let enter = |below: TaskId| !state.intent.contains(&below);
            let walk = Walk {
              enter: Some(&enter),
              ..Walk::default()
            };
            for id in &state.intent {
              let owner = &state.live[id];
              let reached: Vec<_> = state.walk_down(Node::Task(*id), walk).collect();
              let rows: Vec<Row> = reached
                .iter()
                .map(|found| Row {
                  live: found.live.is_some(),
                  background: found.node.background,
                  mark: found.live.map_or(Mark::Clear, |live| marks.effective(live)),
                })
                .collect();
              for (found, mark) in reached.iter().zip(life::cascade(owner, &rows)) {
                if let Some(live) = found.live {
                  marks.set(live, mark);
                }
              }
            }
          }
          for id in pass_checks {
            let waiter = inner.lock().live.get(&id).cloned();
            let Some(TaskState::Waiting { on, policy, .. }) = waiter.map(|waiter| waiter.state)
            else {
              continue;
            };
            let members = inner.members(&on).await?;
            let joined = life::join(policy, &members);
            let state = inner.lock();
            for (member, abort) in on.iter().zip(joined.abort) {
              if !abort {
                continue;
              }
              if let Some(record) = state.live.get(member) {
                marks.set(record, life::merge(marks.effective(record), Mark::Request));
              }
            }
          }
          marks.apply(&tx)?;
          for id in queued {
            let below = inner.lock().below_cancelled(Node::Conversation(id));
            if below {
              (inner.withdraw_inputs)(tx.clone(), id).await?;
            }
          }
          inner.finalize(&tx).await
        },
        &self.context,
        TransactionScope::default(),
      )
      .await;
    if let Err(error) = result {
      self.fail_session(error);
    }
    self.settle_idle();
  }

  async fn members(&self, ids: &[TaskId]) -> SessionResult<Vec<Member>> {
    let mut members = Vec::with_capacity(ids.len());
    for id in ids {
      let live = self.lock().live.get(id).cloned();
      let record = match live {
        Some(record) => Some(record),
        None => self.storage.task(*id, &self.context).await?,
      };
      members.push(Member {
        live: record.as_ref().is_some_and(is_live),
        failed: record.as_ref().is_some_and(failed_outcome),
      });
    }
    Ok(members)
  }

  async fn finalize(&self, tx: &Tx) -> SessionResult<()> {
    let mut round: Vec<TaskId> = self.lock().finalize_checks.drain(..).collect();
    let mut done: HashSet<TaskId> = HashSet::new();
    let mut overlay = Overlay::of(tx);
    while !round.is_empty() {
      let mut next: IndexSet<TaskId> = IndexSet::new();
      for id in round {
        if done.contains(&id) {
          continue;
        }
        let held = {
          let state = self.lock();
          let record = state.candidate(id, Some(&overlay));
          let holding = record.filter(|record| record.state.status() == TaskStatus::Completing);
          let enter = |below: TaskId| !done.contains(&below);
          let walk = Walk {
            overlay: Some(&overlay),
            enter: Some(&enter),
            ..Walk::default()
          };
          holding.map(|record| (record.clone(), state.owned_work(id, walk)))
        };
        let Some((record, owned)) = held else {
          continue;
        };
        let finalized = life::finalize(&record, owned)?;
        let TaskState::Terminal { outcome } = &finalized else {
          continue;
        };
        let settled = scheduler_outcome(outcome);
        let terminal = with_state(&record, finalized);
        tx.set_task(terminal.clone())?;
        overlay.tasks.insert(id, terminal);
        done.insert(id);
        if let Some(outcome) = settled {
          (self.settle_outcome)(tx.clone(), record.clone(), outcome).await?;
        }
        let above = self
          .lock()
          .nearest_live_above(TaskNode::of(&record), Some(&overlay))
          .filter(|above| matches!(above.state, TaskState::Completing { .. }))
          .map(|above| above.id);
        if let Some(above) = above {
          next.insert(above);
        }
      }
      round = next.into_iter().collect();
    }
    Ok(())
  }

  pub(super) async fn terminate(
    &self,
    tx: &Tx,
    record: &AnyTaskRecord,
    outcome: SchedulerOutcome,
  ) -> SessionResult<()> {
    self.load_scopes(Queued::Skip).await?;
    let overlay = Overlay::of(tx);
    let owned = self.lock().owned_work(
      record.id,
      Walk {
        overlay: Some(&overlay),
        ..Walk::default()
      },
    );
    let state = life::settle(record, &outcome.outcome(), owned)?;
    let terminal = state.status() == TaskStatus::Terminal;
    tx.set_task(with_state(record, state))?;
    if !terminal {
      return Ok(());
    }
    (self.settle_outcome)(tx.clone(), record.clone(), outcome).await
  }
}

#[derive(Default)]
struct Marks(IndexMap<TaskId, (AnyTaskRecord, Mark)>);

impl Marks {
  fn effective(&self, record: &AnyTaskRecord) -> Mark {
    self
      .0
      .get(&record.id)
      .map_or_else(|| life::mark_of(record), |(_, mark)| *mark)
  }

  fn set(&mut self, record: &AnyTaskRecord, mark: Mark) {
    if mark != life::mark_of(record) {
      self.0.insert(record.id, (record.clone(), mark));
    }
  }

  fn apply(self, tx: &Tx) -> SessionResult<()> {
    for (record, mark) in self.0.into_values() {
      tx.set_task(life::with_mark(&record, mark))?;
    }
    Ok(())
  }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum KeepRestart {
  No,
  Yes,
}

fn scheduler_outcome(outcome: &TaskOutcome) -> Option<SchedulerOutcome> {
  match outcome {
    TaskOutcome::Faulted { error } => Some(SchedulerOutcome::Faulted {
      error: error.clone(),
    }),
    TaskOutcome::Orphaned { reason } => Some(SchedulerOutcome::Orphaned {
      reason: reason.clone(),
    }),
    TaskOutcome::Completed { .. } | TaskOutcome::Failed { .. } | TaskOutcome::Aborted { .. } => {
      None
    }
  }
}
