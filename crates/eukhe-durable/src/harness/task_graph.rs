use std::collections::HashMap;
use std::sync::Arc;

use eukhe_chord::context::Context;
use eukhe_chord::delta::{apply_immutable, Op, Seg};
use eukhe_chord::json::{from_json, to_json, JsonObject, JsonValue};
use eukhe_chord::AttachedReplicatedState;
use futures::future::BoxFuture;
use serde::{Deserialize, Serialize};

use crate::harness::mount::{Revision, Views};
use crate::harness::util::scan_all;
use crate::session::{CommittedWatch, ObservedValue, Ops, Session, SessionError, SessionResult};
use crate::types::{
  AnyTaskRecord, CommitChange, CommitPublication, ConversationId, ConversationQuery, JoinPolicy,
  Storage, TaskId, TaskOutcomeStatus, TaskQuery, TaskState, TaskStatus,
};

const LIVE_STATUSES: [TaskStatus; 4] = [
  TaskStatus::Pending,
  TaskStatus::Running,
  TaskStatus::Waiting,
  TaskStatus::Completing,
];
const SCAN_PAGE_SIZE: usize = 256;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "camelCase")]
pub enum TaskGraphState {
  Pending {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    phase: Option<String>,
  },
  Running {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    phase: Option<String>,
  },
  Waiting {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    phase: Option<String>,
    on: Vec<TaskId>,
    policy: JoinPolicy,
  },
  Completing {
    outcome: TaskOutcomeStatus,
  },
}

impl TaskGraphState {
  #[must_use]
  pub fn status(&self) -> &'static str {
    match self {
      Self::Pending { .. } => "pending",
      Self::Running { .. } => "running",
      Self::Waiting { .. } => "waiting",
      Self::Completing { .. } => "completing",
    }
  }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskGraphNode {
  pub id: TaskId,
  pub kind: String,
  pub conversation_id: ConversationId,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub owner: Option<TaskId>,
  pub background: bool,
  pub abort_requested: bool,
  pub state: TaskGraphState,
  pub conversations: Vec<ConversationId>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TaskGraph(JsonValue);

impl TaskGraph {
  #[must_use]
  pub fn json(&self) -> &JsonValue {
    &self.0
  }

  /// # Panics
  #[must_use]
  pub fn tasks(&self) -> &JsonObject {
    match &self.0["tasks"] {
      JsonValue::Object(tasks) => tasks,
      JsonValue::Null
      | JsonValue::Bool(_)
      | JsonValue::Number(_)
      | JsonValue::String(_)
      | JsonValue::Array(_) => unreachable!("a task graph always holds a tasks object"),
    }
  }

  /// # Errors
  pub fn node(&self, id: TaskId) -> SessionResult<Option<TaskGraphNode>> {
    self
      .tasks()
      .get(&id.to_string())
      .map(from_json)
      .transpose()
      .map_err(SessionError::from)
  }

  /// # Errors
  pub fn nodes(&self) -> SessionResult<Vec<TaskGraphNode>> {
    self
      .tasks()
      .values()
      .map(|node| from_json(node).map_err(SessionError::from))
      .collect()
  }

  #[must_use]
  pub fn same(&self, other: &Self) -> bool {
    self.0.strict_equals(&other.0)
  }
}

impl ObservedValue for TaskGraph {
  fn is_retirement(&self) -> bool {
    false
  }

  fn to_json(&self) -> JsonValue {
    self.0.clone()
  }
}

pub type TaskGraphWatch = CommittedWatch<TaskGraph>;

pub(super) type TaskGraphView = Views<TaskGraph>;

impl Revision for TaskGraph {
  type Key = ();
  type Metadata = ();

  async fn build(
    _session: &Session,
    storage: &dyn Storage,
    (): (),
    cx: &Context,
  ) -> SessionResult<(Self, ())> {
    let mut records: Vec<AnyTaskRecord> = Vec::new();
    for status in LIVE_STATUSES {
      let query = TaskQuery {
        status: Some(status),
        ..TaskQuery::default()
      };
      records.extend(
        scan_all(|cursor| {
          let query = query.clone();
          async move {
            Ok(
              storage
                .scan_tasks(&query, SCAN_PAGE_SIZE, cursor.as_ref(), cx)
                .await?,
            )
          }
        })
        .await?,
      );
    }
    records.sort_by_key(|record| record.id);
    let mut tasks = JsonObject::with_capacity(records.len());
    for record in &records {
      let query = ConversationQuery {
        owner_task_id: Some(record.id),
        ..ConversationQuery::default()
      };
      let owned = scan_all(|cursor| async move {
        Ok(
          storage
            .scan_conversations(&query, SCAN_PAGE_SIZE, cursor.as_ref(), cx)
            .await?,
        )
      })
      .await?;
      let mut conversations: Vec<ConversationId> =
        owned.iter().map(|conversation| conversation.id).collect();
      conversations.sort_unstable();
      tasks.insert(
        record.id.to_string(),
        to_json(&node_of(record, conversations))?,
      );
    }
    let mut root = JsonObject::with_capacity(1);
    root.insert("tasks", JsonValue::Object(Arc::new(tasks)));
    Ok((TaskGraph(JsonValue::Object(Arc::new(root))), ()))
  }

  fn reduce(
    &self,
    (): (),
    _metadata: &mut (),
    publication: &CommitPublication,
  ) -> Option<(Self, Ops)> {
    let mut ops: Vec<Op> = Vec::new();
    let mut changed: HashMap<String, Option<TaskGraphNode>> = HashMap::new();
    let node =
      |changed: &HashMap<String, Option<TaskGraphNode>>, key: &str| -> Option<TaskGraphNode> {
        match changed.get(key) {
          Some(node) => node.clone(),
          None => self.tasks().get(key).map(decode_node),
        }
      };
    for change in &publication.changes {
      let CommitChange::Task(record) = change else {
        continue;
      };
      let key = record.id.to_string();
      let previous = node(&changed, &key);
      if matches!(record.state, TaskState::Terminal { .. }) {
        if previous.is_none() {
          continue;
        }
        ops.push(Op::Delete(vec![
          Seg::from("tasks"),
          Seg::from(key.as_str()),
        ]));
        changed.insert(key, None);
        continue;
      }
      let next = node_of(
        record,
        previous
          .as_ref()
          .map_or_default(|previous| previous.conversations.clone()),
      );
      let json = node_json(&next);
      if previous
        .as_ref()
        .is_some_and(|previous| node_json(previous).to_string() == json.to_string())
      {
        continue;
      }
      ops.push(Op::Set(
        vec![Seg::from("tasks"), Seg::from(key.as_str())],
        json,
      ));
      changed.insert(key, Some(next));
    }
    let mut created: Vec<(String, Vec<ConversationId>)> = Vec::new();
    for change in &publication.changes {
      let CommitChange::Conversation(conversation) = change else {
        continue;
      };
      let Some(owner) = &conversation.owner else {
        continue;
      };
      let key = owner.task_id.to_string();
      if node(&changed, &key).is_none() {
        continue;
      }
      match created.iter_mut().find(|(other, _)| *other == key) {
        Some((_, ids)) => ids.push(conversation.id),
        None => created.push((key, vec![conversation.id])),
      }
    }
    for (key, ids) in created {
      let Some(owner) = node(&changed, &key) else {
        continue;
      };
      let mut conversations = owner.conversations;
      conversations.extend(ids);
      conversations.sort_unstable();
      let json = to_json(&conversations).expect("conversation IDs are JSON");
      ops.push(Op::Set(
        vec![
          Seg::from("tasks"),
          Seg::from(key.as_str()),
          Seg::from("conversations"),
        ],
        json,
      ));
    }
    if ops.is_empty() {
      return None;
    }
    let next =
      apply_immutable(self.json(), &ops).expect("graph operations apply to the mounted graph");
    Some((TaskGraph(next), Ops::from(ops)))
  }
}

fn decode_node(json: &JsonValue) -> TaskGraphNode {
  from_json(json).expect("mounted graph nodes decode")
}

fn node_json(node: &TaskGraphNode) -> JsonValue {
  to_json(node).expect("graph nodes are JSON")
}

fn node_of(record: &AnyTaskRecord, conversations: Vec<ConversationId>) -> TaskGraphNode {
  TaskGraphNode {
    id: record.id,
    kind: record.kind.clone(),
    conversation_id: record.conversation_id,
    owner: record.owner,
    background: record.background,
    abort_requested: record.abort_requested,
    state: state_of(&record.state),
    conversations,
  }
}

fn state_of(state: &TaskState) -> TaskGraphState {
  match state {
    TaskState::Pending { checkpoint } => TaskGraphState::Pending {
      phase: phase_of(checkpoint),
    },
    TaskState::Running { checkpoint } => TaskGraphState::Running {
      phase: phase_of(checkpoint),
    },
    TaskState::Waiting {
      checkpoint,
      on,
      policy,
    } => TaskGraphState::Waiting {
      phase: phase_of(checkpoint),
      on: on.clone(),
      policy: *policy,
    },
    TaskState::Completing { outcome } | TaskState::Terminal { outcome } => {
      TaskGraphState::Completing {
        outcome: outcome.status(),
      }
    }
  }
}

fn phase_of(checkpoint: &JsonValue) -> Option<String> {
  checkpoint["phase"].as_str().map(str::to_owned)
}

#[cfg(test)]
pub(crate) fn graph_from_json(value: JsonValue) -> TaskGraph {
  TaskGraph(value)
}

impl crate::harness::Harness {
  #[must_use = "the state is attached only when the future runs"]
  pub fn task_graph(
    &self,
    cx: &Context,
  ) -> BoxFuture<'static, SessionResult<AttachedReplicatedState>> {
    self.core().task_graph().state((), cx)
  }

  #[must_use = "the watch is attached only when the future runs"]
  pub fn watch_task_graph(
    &self,
    cx: &Context,
  ) -> BoxFuture<'static, SessionResult<TaskGraphWatch>> {
    self.core().task_graph().watch((), cx)
  }
}
