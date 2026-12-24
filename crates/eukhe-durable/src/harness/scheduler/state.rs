use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use indexmap::{IndexMap, IndexSet};

use crate::harness::util::Waiters;
use crate::session::{SessionError, Unsubscribe};
use crate::tasks::{AnyTask, SettledTask};
use crate::types::{AnyTaskRecord, ConversationId, TaskId};

pub(super) use super::contexts::{Expiry, KeptContext};
use super::invocation::Invocation;
use super::ownership::{Links, Node, TaskNode};

#[derive(Clone)]
pub(super) struct FailedMigration {
  pub(super) task: AnyTask,
  pub(super) error: SessionError,
}

#[derive(Default)]
#[expect(
  clippy::struct_excessive_bools,
  reason = "the TS scheduler's independent flags: #enabled, #closing, #dirty, #draining, #reconcileScheduled, #sweepScheduled, #cascadePending"
)]
pub(super) struct State {
  pub(super) live: IndexMap<TaskId, AnyTaskRecord>,
  pub(super) invocations: HashMap<TaskId, Arc<Invocation>>,
  pub(super) failed_migrations: HashMap<TaskId, FailedMigration>,
  pub(super) edges: HashMap<ConversationId, Option<TaskId>>,
  pub(super) settled: HashMap<TaskId, TaskNode>,
  pub(super) drop_queue: HashSet<Node>,
  pub(super) below: Links,
  pub(super) roots: HashSet<ConversationId>,
  pub(super) unloaded: IndexSet<TaskId>,
  pub(super) intent: IndexSet<TaskId>,
  pub(super) runnable: IndexSet<TaskId>,
  pub(super) finalize_checks: IndexSet<TaskId>,
  pub(super) waiters: HashMap<TaskId, IndexSet<TaskId>>,
  pub(super) fail_fast_checks: IndexSet<TaskId>,
  pub(super) abandoned: IndexSet<TaskId>,
  pub(super) reconcile_scheduled: bool,
  pub(super) sweep_scheduled: bool,
  pub(super) cascade_pending: bool,
  pub(super) unsubscribe_registry: Option<Unsubscribe>,
  pub(super) subscriptions: Vec<Unsubscribe>,
  pub(super) task_waiters: Waiters<TaskId, SettledTask>,
  pub(super) idle_waiters: Waiters<Option<ConversationId>, ()>,
  pub(super) enabled: bool,
  pub(super) closing: bool,
  pub(super) dirty: bool,
  pub(super) draining: bool,
  pub(super) contexts: HashMap<ConversationId, KeptContext>,
  pub(super) expiry: Option<Expiry>,
}

#[cfg(test)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct IndexSizes {
  pub(crate) live: usize,
  pub(crate) settled: usize,
  pub(crate) edges: usize,
  pub(crate) below: usize,
  pub(crate) roots: usize,
  pub(crate) unloaded: usize,
  pub(crate) drop_queue: usize,
}
