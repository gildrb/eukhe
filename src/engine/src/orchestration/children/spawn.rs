use std::borrow::Cow;
use std::sync::{Arc, Mutex, PoisonError};

use anyhow::{anyhow, bail};
use eukhe_bend::rules::agent_tree::{Dir, Lim};
use eukhe_chord::json::to_json;
use eukhe_durable::harness::types::{
  SubmissionDraft, ToolExecutionApi, ToolExecutionApiExt, WriteSubmissionDraft,
};
use eukhe_durable::harness::Harness;
use eukhe_durable::session::SessionError;
use eukhe_durable::types::{ConversationId, TaskId, TaskOutcome, TaskState};
use eukhe_types::acceptance::{AcceptanceSeed, CheckSpec};
use eukhe_types::budget::{BudgetAmounts, BudgetDimension, BudgetLimits, BudgetReport};
use eukhe_types::custom_type::SPAWN_FAILED_NOTICE_CUSTOM_TYPE;
use eukhe_types::daemon::agent_tree::{TreePlace, TreeRole};
use serde::Deserialize;
use serde_json::{json, Map, Value};

use super::budget::{allot, give_back, named_budget, Allotment};
use super::depth::read_max_depth_override;
use super::host::{ChildMessageKind, RlmChildVerdict};
use super::notice::rlm_child_label;
use super::registry::{
  child_identity, read_children, tx_children, tx_put_row, tx_update_row, ChildRow, ChildRun,
  ChildStatus,
};
use super::requests::{
  commit, conversation_of, cx, list_argument, now_ms, optional_count, trimmed, watch_children,
  whole_ms,
};
use super::task::{child_options, ChildTaskInput, ReportMode, TreeSpawn};
use super::tree::{self, Half, Local, Slot, SplitRequest};
use super::wire::RlmSpawnHandle;
use super::Children;
use crate::execution::kernel::rlm_runtime::{
  create_default_rlm_subagent_session_name, kwargs_from_payload,
  normalize_requested_rlm_subagent_model, normalize_requested_rlm_subagent_session_name,
  normalize_requested_rlm_subagent_thinking_level,
};
use crate::execution::rlm::{optional, CustomNotice};
use crate::orchestration::agent_messaging::assert_direct_agent_message_target;
use crate::session::deps::HostCall;

pub(super) const NO_SPAWN_RUNTIME: &str =
  "rlm.spawn requires a daemon-backed session: this session has no RLM child runtime";

const SPAWN_KEYS: [&str; 8] = [
  "name",
  "model",
  "thinking",
  "label",
  "accept",
  "accept_intent",
  "accept_returns",
  "phase",
];

#[derive(Default)]
pub(super) struct SpawnKwargs {
  pub(super) name: Option<String>,
  pub(super) model: Option<String>,
  pub(super) thinking: Option<String>,
  pub(super) label: Option<String>,
  pub(super) phase: Option<String>,
  pub(super) report: ReportMode,
  pub(super) budget: Option<BudgetLimits>,
  pub(super) accept: Option<AcceptanceSeed>,
}

fn spawn_kwargs(
  kwargs: &Map<String, Value>,
  operation: &str,
  more: &[&str],
) -> anyhow::Result<SpawnKwargs> {
  let mut unsupported: Vec<&str> = kwargs
    .keys()
    .map(String::as_str)
    .filter(|key| !SPAWN_KEYS.contains(key) && !more.contains(key))
    .collect();
  if !unsupported.is_empty() {
    unsupported.sort_unstable();
    bail!("Unsupported {operation} kwargs: {}", unsupported.join(", "));
  }
  let name = optional_string_kwarg(kwargs, "name", operation)?;
  let name = normalize_requested_rlm_subagent_session_name(name, operation)?;
  name
    .as_deref()
    .map(assert_direct_agent_message_target)
    .transpose()?;
  let model = optional_string_kwarg(kwargs, "model", operation)?;
  let model = normalize_requested_rlm_subagent_model(model, operation)?;
  let thinking = optional_string_kwarg(kwargs, "thinking", operation)?;
  let thinking =
    normalize_requested_rlm_subagent_thinking_level(thinking, operation)?.map(String::from);
  let text = |key: &str| -> anyhow::Result<Option<String>> {
    Ok(
      optional_string_kwarg(kwargs, key, operation)?
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned),
    )
  };
  let report = if let Some(value) = optional_string_kwarg(kwargs, "report", operation)? {
    if value == "silent" {
      ReportMode::Silent
    } else if value == "inbox" {
      ReportMode::Inbox
    } else {
      bail!("{operation} report must be \"inbox\" or \"silent\"");
    }
  } else {
    ReportMode::Inbox
  };
  Ok(SpawnKwargs {
    name,
    model,
    thinking,
    label: text("label")?,
    phase: text("phase")?,
    report,
    budget: named_budget(kwargs, operation)?,
    accept: spawn_acceptance(kwargs, operation)?,
  })
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
struct NodeKwarg {
  role: TreeRole,
  path: String,
  units: Vec<String>,
  scope: Vec<bool>,
  #[serde(default)]
  deadline_ms: Option<u64>,
}

impl NodeKwarg {
  fn spawn(self) -> anyhow::Result<TreeSpawn> {
    if self.units.len() != self.scope.len() {
      bail!("rlm.spawn node scope must hold one bool per unit");
    }
    let units: Vec<String> = self
      .units
      .iter()
      .map(|unit| tree::unit_path(unit))
      .collect();
    Ok(TreeSpawn {
      place: TreePlace {
        role: self.role,
        scope: tree::paths(&units, &self.scope),
        path: self.path,
        deadline: self.deadline_ms,
      },
      units,
      scope: self.scope,
      slot: Slot::External,
    })
  }
}

pub(super) struct SpawnSpec {
  pub(super) prompt: String,
  pub(super) kwargs: SpawnKwargs,
  pub(super) details: Option<Map<String, Value>>,
  pub(super) user_entries: Vec<u64>,
  pub(super) worker: bool,
  pub(super) items: Vec<String>,
}

impl SpawnSpec {
  fn from_kwargs(
    prompt: &str,
    kwargs: &Map<String, Value>,
    operation: &str,
    more: &[&str],
  ) -> anyhow::Result<Self> {
    Ok(Self {
      prompt: prompt.to_owned(),
      kwargs: spawn_kwargs(kwargs, operation, more)?,
      details: None,
      user_entries: Vec::new(),
      worker: false,
      items: item_list(kwargs.get("items"), operation)?,
    })
  }
}

pub(super) enum Admission {
  Help,
  Split(SplitRequest),
  External(TreeSpawn),
}

struct Placed {
  children: Vec<(TreeSpawn, Option<BudgetLimits>)>,
  local: Option<Local>,
}

fn open_local(place: &TreePlace, report: Option<&BudgetReport>) -> Local {
  let dimension = report.and_then(|report| tree::dimension(&report.limits));
  let limit = report
    .zip(dimension)
    .map_or(Lim::Unlimited, |(report, dimension)| {
      Lim::Value(report.free.get(dimension))
    });
  Local::open(place, limit, dimension)
}

struct Gathered {
  place: Option<TreePlace>,
  report: Option<BudgetReport>,
  keep: BudgetAmounts,
  now: u64,
}

fn place_of(place: Option<&TreePlace>) -> Result<&TreePlace, String> {
  place.ok_or_else(|| tree::OUTSIDE_TREE.to_owned())
}

impl Gathered {
  fn carve(
    &self,
    local: &Local,
    limit: Lim,
    deadline: Lim,
    named: Option<BudgetLimits>,
  ) -> Option<BudgetLimits> {
    if let (Lim::Value(amount), Some(dimension), Some(report)) =
      (limit, local.dimension, &self.report)
    {
      let time_left = Local::deadline_of(deadline).map(|at| at.saturating_sub(self.now));
      Some(tree::child_limits(report, dimension, amount, time_left))
    } else {
      named
    }
  }

  fn place(&self) -> Result<&TreePlace, String> {
    place_of(self.place.as_ref())
  }
}

fn child_place(place: &TreePlace, dir: Dir, half: &Half) -> TreePlace {
  let (role, step) = if dir == Dir::Left {
    (TreeRole::Left, 'L')
  } else {
    (TreeRole::Right, 'R')
  };
  TreePlace {
    role,
    scope: half.scope.clone(),
    path: format!("{}{step}", place.path),
    deadline: Local::deadline_of(half.deadline),
  }
}

fn place_children(
  admission: &Admission,
  local: Option<&Local>,
  facts: &Gathered,
  named: Option<BudgetLimits>,
) -> Result<Placed, String> {
  let local_at = |place: &TreePlace| {
    local
      .cloned()
      .unwrap_or_else(|| open_local(place, facts.report.as_ref()))
  };
  match admission {
    Admission::Help => {
      let place = facts.place()?;
      let local = local_at(place);
      let amount = named
        .zip(local.dimension)
        .and_then(|(limits, dimension)| limits.get(dimension))
        .unwrap_or_else(|| local.help_amount());
      let (local, index) = local
        .help(amount)
        .map_err(|refusal| refusal.text().to_owned())?;
      let help = &local.crown().helps[index];
      let tree = TreeSpawn {
        place: TreePlace {
          role: TreeRole::Help,
          scope: Vec::new(),
          path: place.path.clone(),
          deadline: Local::deadline_of(help.deadline),
        },
        units: Vec::new(),
        scope: Vec::new(),
        slot: Slot::Help { index },
      };
      let limits = facts.carve(&local, help.limit, help.deadline, named);
      Ok(Placed {
        children: vec![(tree, limits)],
        local: Some(local),
      })
    }
    Admission::Split(request) => {
      let place = facts.place()?;
      let local = local_at(place);
      let worst = local
        .dimension
        .map_or(0, |dimension| facts.keep.get(dimension));
      let (local, halves) = local
        .split(request, worst)
        .map_err(|refusal| refusal.text().to_owned())?;
      let mut children = Vec::with_capacity(2);
      for (dir, half) in [(Dir::Left, &halves.left), (Dir::Right, &halves.right)] {
        let tree = TreeSpawn {
          place: child_place(place, dir, half),
          units: local.units.clone(),
          scope: half.mask.clone(),
          slot: Slot::Side { dir },
        };
        children.push((tree, facts.carve(&local, half.limit, half.deadline, None)));
      }
      Ok(Placed {
        children,
        local: Some(local),
      })
    }
    Admission::External(tree) => Ok(Placed {
      children: vec![(tree.clone(), named)],
      local: None,
    }),
  }
}

pub(super) async fn admit_spawns(
  children: &Arc<Children>,
  api: Option<&Arc<dyn ToolExecutionApi>>,
  specs: Vec<SpawnSpec>,
  admission: Admission,
) -> anyhow::Result<Vec<RlmSpawnHandle>> {
  if !children.has_runtime {
    bail!("{NO_SPAWN_RUNTIME}");
  }
  let Some(api) = api else {
    bail!("rlm.spawn must run inside a tool call");
  };
  let harness = children.harness.require()?;
  let conversation_id = api.conversation_id();
  let max_depth = read_max_depth_override(&harness, conversation_id, &cx())
    .await?
    .unwrap_or(children.services.rlm_max_depth);
  let child_depth = children.services.rlm_depth + 1;
  let gate = Arc::clone(&children.services.budget);
  let facts = Gathered {
    place: children.services.place.clone(),
    report: gate.report(),
    keep: gate.keep(),
    now: whole_ms(now_ms()),
  };
  let spawned_by_request_id = children.request_anchor(api.as_ref());
  let task = children.task.as_definition_ref();
  let parent_session_id = children.services.parent_session_id.clone();
  let started_at = now_ms();
  let carved = Arc::new(Mutex::new(Vec::new()));
  let taken = Arc::clone(&carved);
  let committed = api
    .commit(
      move |tx| async move {
        let state = tx_children(&tx, conversation_id).await?;
        let mut taken_names: Vec<&str> =
          state.live().map(|row| row.session_name.as_str()).collect();
        for name in specs.iter().filter_map(|spec| spec.kwargs.name.as_deref()) {
          if taken_names.contains(&name) {
            return Err(SessionError::error(spawn_name_unavailable(
              name,
              child_depth,
            )));
          }
          taken_names.push(name);
        }
        let named = specs.first().and_then(|spec| spec.kwargs.budget);
        let previous = tree::tx_local(&tx, conversation_id).await?;
        let placed = place_children(&admission, previous.as_ref(), &facts, named)
          .map_err(SessionError::error)?;
        let mut local = placed.local;
        let mut task_ids = Vec::with_capacity(specs.len());
        let mut allotments = Vec::with_capacity(specs.len());
        for (spec, (tree, limits)) in specs.into_iter().zip(placed.children) {
          let slot = tree.slot;
          let input = ChildTaskInput {
            prompt: spec.prompt,
            model: spec.kwargs.model,
            thinking: spec.kwargs.thinking,
            spawned_by_request_id: Some(spawned_by_request_id.clone()),
            max_depth: Some(max_depth),
            tree: Some(tree),
            owed: None,
            report: spec.kwargs.report,
            child: None,
            kind: ChildMessageKind::Task,
            details: spec.details,
            user_entries: spec.user_entries,
            worker: spec.worker,
            accept: spec.kwargs.accept,
            items: spec.items,
            queue_target: None,
          };
          let task_id = tx
            .create_task(
              Arc::clone(&task),
              to_json(&input)?,
              child_options(conversation_id),
            )
            .await?;
          if let Some(local) = local.as_mut() {
            if let Slot::Side { dir: Dir::Left } = slot {
              local.left = Some(task_id.get());
            } else if let Slot::Side { dir: Dir::Right } = slot {
              local.right = Some(task_id.get());
            } else if let Slot::Help { .. } = slot {
              local.helps.push(task_id.get());
            }
          }
          let identity = child_identity(&parent_session_id, task_id);
          let session_name = spec.kwargs.name.unwrap_or_else(|| {
            create_default_rlm_subagent_session_name(&input.prompt, &identity.rlm_child_id)
          });
          let row = ChildRow {
            task_id: task_id.get(),
            rlm_child_id: identity.rlm_child_id,
            session_id: identity.session_id,
            session_name,
            label: spec
              .kwargs
              .label
              .unwrap_or_else(|| rlm_child_label(&input.prompt)),
            started_at,
            run: ChildRun::Spawning {
              acceptance: input
                .accept
                .as_ref()
                .map(|seed| RlmChildVerdict::pending(seed.specs().len())),
              error: None,
            },
            active_session_id: None,
            session_dir: None,
            model: None,
            replied_since_task: false,
            deletion: None,
            report_submission: None,
            usage: None,
            progress: None,
            reporter: None,
            handback: None,
            phase: spec.kwargs.phase,
            answer: None,
            task: None,
            worker: input.worker,
            patch: None,
          };
          tx_put_row(&tx, conversation_id, &row).await?;
          allotments.extend(limits.map(|limits| Allotment {
            session_id: row.session_id,
            limits,
          }));
          task_ids.push(task_id);
        }
        if let Some(local) = &local {
          tree::tx_put_local(&tx, conversation_id, local).await?;
        }
        let allotted = allot(&gate, allotments).await?;
        *taken.lock().unwrap_or_else(PoisonError::into_inner) = allotted;
        Ok((task_ids, previous))
      },
      &cx(),
    )
    .await;
  let (task_ids, previous) = match committed {
    Ok(admitted) => admitted,
    Err(error) => {
      return_carves(children, &carved, "a spawn that was not admitted").await;
      return Err(anyhow!("{error}"));
    }
  };
  let mut handles = Vec::with_capacity(task_ids.len());
  let mut failures = Vec::new();
  for task_id in &task_ids {
    (wait_for_admission(&harness, conversation_id, *task_id).await).map_or_else(
      |error| failures.push(error),
      |row| {
        handles.push(RlmSpawnHandle {
          rlm_child_id: row.rlm_child_id,
          name: row.session_name,
          session_dir: row.session_dir.unwrap_or_default(),
          model: row.model.unwrap_or_default(),
        });
      },
    );
  }
  if failures.is_empty() {
    return Ok(handles);
  }
  if handles.is_empty() {
    rollback_admission(
      &harness,
      children,
      conversation_id,
      task_ids,
      &carved,
      previous,
    )
    .await;
    if failures.len() == 1 {
      return Err(failures.swap_remove(0));
    }
  }
  let failed = failures
    .into_iter()
    .map(|error| format!("{error:#}"))
    .collect::<Vec<_>>()
    .join("; ");
  if handles.is_empty() {
    return Err(anyhow!(failed));
  }
  let started: Vec<&str> = handles.iter().map(|handle| handle.name.as_str()).collect();
  Err(anyhow!(
    "{failed}; started anyway: {} (rlm.list_subagents lists them)",
    started.join(", ")
  ))
}

async fn rollback_admission(
  harness: &Harness,
  children: &Children,
  conversation_id: ConversationId,
  tasks: Vec<TaskId>,
  carved: &Mutex<Vec<String>>,
  previous: Option<Local>,
) {
  let rollback = commit(harness, conversation_id, move |tx| async move {
    if let Some(local) = previous {
      tree::tx_put_local(&tx, conversation_id, &local).await?;
    } else {
      {
        tx.doc(&tree::TREE_DOC, conversation_id)
          .await?
          .set("local", Value::Null)?;
      }
    }
    for task_id in &tasks {
      if let Err(error) = tx_update_row(&tx, conversation_id, *task_id, |row| {
        row.mark_deleted("the child never started: its spawn failed");
      })
      .await
      {
        tracing::warn!(%error, "a rolled-back spawn's row was already gone");
      }
    }
    Ok(())
  })
  .await;
  if let Err(error) = rollback {
    tracing::warn!(%error, "rolling back a spawn whose children never started");
  }
  return_carves(children, carved, "a spawn whose children never started").await;
}

async fn return_carves(children: &Children, carved: &Mutex<Vec<String>>, reason: &str) {
  let carved = std::mem::take(&mut *carved.lock().unwrap_or_else(PoisonError::into_inner));
  for child in carved {
    if let Err(failure) = give_back(&children.services.budget, &child).await {
      tracing::warn!(
          %child,
          error = %failure,
          "returning the allotment of {reason}"
      );
    }
  }
}

pub(super) async fn run(children: Arc<Children>, call: HostCall) -> anyhow::Result<Value> {
  const OPERATION: &str = "rlm.spawn";
  let Some(prompt) = call.data.get("prompt").and_then(Value::as_str) else {
    bail!("{OPERATION} prompt must be a string");
  };
  let kwargs = kwargs_from_payload(&call.data);
  let node = kwargs
    .get("node")
    .filter(|node| !node.is_null())
    .map(|node| {
      serde_json::from_value::<NodeKwarg>(node.clone())
        .map_err(|error| anyhow!("{OPERATION} node: {error}"))
        .and_then(NodeKwarg::spawn)
    })
    .transpose()?;
  let spec = SpawnSpec::from_kwargs(
    prompt,
    &kwargs,
    OPERATION,
    &["report", "budget", "node", "items"],
  )?;
  let admission = node.map_or(Admission::Help, Admission::External);
  let handles = admit_spawns(&children, call.call.as_ref(), vec![spec], admission).await?;
  let Some(handle) = handles.into_iter().next() else {
    return Err(::core::convert::Into::into(anyhow!(
      "{OPERATION} admitted no child"
    )));
  };
  Ok(serde_json::to_value(&handle)?)
}

fn scope_paths(items: &[Value], what: &str) -> anyhow::Result<Vec<String>> {
  items
    .iter()
    .map(|item| {
      item
        .as_str()
        .map(tree::unit_path)
        .ok_or_else(|| anyhow!("rlm.split {what} must be a list of path strings"))
    })
    .collect()
}

pub(super) fn item_list(value: Option<&Value>, operation: &str) -> anyhow::Result<Vec<String>> {
  let items = list_argument(value, || {
    anyhow!("{operation} items must be a list of item ids")
  })?;
  let ids = items
    .iter()
    .map(|item| {
      trimmed(item)
        .map(str::to_owned)
        .ok_or_else(|| anyhow!("{operation} items must be non-empty strings"))
    })
    .collect::<anyhow::Result<Vec<_>>>()?;
  if let Some(twice) = ids
    .iter()
    .enumerate()
    .find_map(|(at, id)| ids[..at].contains(id).then_some(id))
  {
    bail!("{operation} items name {twice} twice");
  }
  Ok(ids)
}

fn half_spec(data: &Value, side: &str) -> anyhow::Result<(Vec<String>, SpawnSpec)> {
  let operation = format!("rlm.split {side}");
  let Some(half) = data.get(side).and_then(Value::as_object) else {
    bail!("{operation} must be a dict {{\"scope\": [paths], \"task\": str}}");
  };
  let Some(task) = half.get("task").and_then(Value::as_str) else {
    bail!("{operation} task must be a string");
  };
  let Some(paths) = half
    .get("scope")
    .and_then(Value::as_array)
    .filter(|paths| !paths.is_empty())
  else {
    bail!("rlm.split {side} scope must be a non-empty list of paths");
  };
  let scope = scope_paths(paths, &format!("{side} scope"))?;
  let spec = SpawnSpec::from_kwargs(task, half, &operation, &["scope", "task", "items"])?;
  Ok((scope, spec))
}

pub(super) async fn split(children: Arc<Children>, call: HostCall) -> anyhow::Result<Value> {
  let data = &call.data;
  let (left, left_spec) = half_spec(data, "left")?;
  let (right, right_spec) = half_spec(data, "right")?;
  let own = optional(data.get("own"), Value::as_array, || {
    anyhow!("rlm.split own must be a list of paths or None")
  })?
  .map(|items| scope_paths(items, "own"))
  .transpose()?;
  let hold = optional_count(data.get("hold"), "rlm.split", "hold")?;
  let request = SplitRequest {
    left,
    right,
    own,
    hold,
  };
  let handles = admit_spawns(
    &children,
    call.call.as_ref(),
    vec![left_spec, right_spec],
    Admission::Split(request),
  )
  .await?;
  let [left, right]: [RlmSpawnHandle; 2] = handles
    .try_into()
    .map_err(|_| anyhow!("rlm.split admitted other than two children"))?;
  Ok(json!({ "left": left, "right": right }))
}

#[tracing::instrument(skip_all, fields(operation = %operation))]
pub(super) async fn show_spawn_failure(
  children: &Children,
  api: Option<Arc<dyn ToolExecutionApi>>,
  operation: &str,
  error: &anyhow::Error,
) {
  let (Some(api), Some(harness)) = (api, children.harness.get()) else {
    return;
  };
  let notice = CustomNotice::new(
    SPAWN_FAILED_NOTICE_CUSTOM_TYPE,
    format!("{operation} failed: {error:#}"),
    true,
    None,
  );
  let submitted = children
    .services
    .closing
    .admit(|| async {
      let entry = notice.draft()?;
      let Some(conversation) = harness.conversation(api.conversation_id(), &cx()).await? else {
        return Err(::core::convert::Into::into(anyhow!(
          "the calling conversation does not exist"
        )));
      };
      conversation
        .submit(
          SubmissionDraft::Write(WriteSubmissionDraft {
            request_id: Some(format!("spawn-failed:{}", api.call_id())),
            entry,
          }),
          &cx(),
        )
        .await?;
      anyhow::Ok(())
    })
    .await;
  if let Some(Err(failure)) = submitted {
    tracing::warn!(error = %failure, operation, "spawn failure notice not delivered");
  }
}

async fn session_local(
  children: &Children,
  harness: &Harness,
  conversation_id: ConversationId,
) -> anyhow::Result<Local> {
  let place = place_of(children.services.place.as_ref()).map_err(|refusal| anyhow!("{refusal}"))?;
  Ok(
    tree::read_local(harness, conversation_id, &cx())
      .await?
      .unwrap_or_else(|| open_local(place, children.services.budget.report().as_ref())),
  )
}

#[expect(
  clippy::cast_precision_loss,
  reason = "micro-dollars below 2^53 convert exactly"
)]
fn budget_kwarg(dimension: BudgetDimension, amount: u64) -> Value {
  match dimension {
    BudgetDimension::Cost => json!({ "cost_usd": amount as f64 / 1_000_000.0 }),
    BudgetDimension::Tokens => json!({ "tokens": amount }),
    BudgetDimension::Requests => json!({ "requests": amount }),
    BudgetDimension::ToolCalls => json!({ "tool_calls": amount }),
    BudgetDimension::Time => json!({ "time_s": amount / 1000 }),
  }
}

pub(super) async fn tree_facts(children: Arc<Children>, call: HostCall) -> anyhow::Result<Value> {
  let harness = children.harness.require()?;
  let local = session_local(&children, &harness, conversation_of(&call)).await?;
  let facts = local.facts();
  let free = if let (Lim::Value(amount), Some(dimension)) = (facts.free, local.dimension) {
    json!({ "budget": budget_kwarg(dimension, amount) })
  } else {
    Value::Null
  };
  Ok(json!({
      "writeScope": facts.write_scope,
      "path": children.services.place.as_ref().map(|place| place.path.as_str()),
      "cwd": children.services.cwd,
      "free": free,
      "deadlineMs": Local::deadline_of(facts.deadline),
  }))
}

fn check_keys(kind: &str) -> Option<&'static [&'static str]> {
  const CHECK_KEYS: &[(&str, &[&str])] = &[
    (
      "command",
      &["kind", "command", "expect", "timeoutMs", "protect"],
    ),
    ("judge", &["kind", "condition", "evidence", "model"]),
    ("until", &["kind", "command", "timeoutMs"]),
    ("intent", &["kind", "model"]),
  ];
  CHECK_KEYS
    .iter()
    .find(|(name, _)| *name == kind)
    .map(|(_, keys)| *keys)
}

fn spawn_check(index: usize, item: &Value, operation: &str) -> anyhow::Result<CheckSpec> {
  let what = format!("{operation} accept[{index}]");
  let Value::Object(fields) = item else {
    bail!("{what} must be a check object, e.g. {{\"kind\": \"command\", \"command\": \"pytest -q\", \"expect\": 0}}");
  };
  let fields: Cow<'_, Map<String, Value>> = if fields.contains_key("timeout_ms") {
    Cow::Owned(
      fields
        .iter()
        .map(|(key, value)| {
          let key = if key == "timeout_ms" {
            "timeoutMs"
          } else {
            key.as_str()
          };
          (key.to_owned(), value.clone())
        })
        .collect(),
    )
  } else {
    Cow::Borrowed(fields)
  };
  let kind = fields
    .get("kind")
    .and_then(Value::as_str)
    .unwrap_or_default();
  let Some(keys) = check_keys(kind) else {
    bail!("{what} kind must be \"command\", \"judge\", \"until\" or \"intent\"");
  };
  if let Some(key) = fields.keys().find(|key| !keys.contains(&key.as_str())) {
    bail!(
      "{what} has the unknown key {key:?}; a {kind} check takes {}",
      keys.join(", ")
    );
  }
  let check = CheckSpec::deserialize(&*fields)
    .map_err(|error| anyhow!("{what} is not a {kind} check: {error}"))?;
  if let Some(missing) = crate::acceptance::missing_requirement(&check) {
    bail!("{what} needs {}", missing.missing);
  }
  Ok(check)
}

fn spawn_acceptance(
  kwargs: &Map<String, Value>,
  operation: &str,
) -> anyhow::Result<Option<AcceptanceSeed>> {
  let given = |key: &str| kwargs.get(key).filter(|value| !value.is_null());
  let Some(accept) = given("accept") else {
    if let Some(key) = ["accept_intent", "accept_returns"]
      .into_iter()
      .find(|key| given(key).is_some())
    {
      bail!("{operation} {key} needs accept (the child's acceptance checks)");
    }
    return Ok(None);
  };
  let Value::Array(items) = accept else {
    bail!("{operation} accept must be a list of checks, e.g. [{{\"kind\": \"command\", \"command\": \"pytest -q\", \"expect\": 0}}]");
  };
  let checks = items
    .iter()
    .enumerate()
    .map(|(index, item)| spawn_check(index, item, operation))
    .collect::<anyhow::Result<Vec<_>>>()?;
  let intent = optional(kwargs.get("accept_intent"), Value::as_bool, || {
    anyhow!("{operation} accept_intent must be a bool")
  })?
  .unwrap_or(true);
  let max_returns = optional_count(given("accept_returns"), operation, "accept_returns")?;
  let seed = AcceptanceSeed {
    checks,
    max_returns,
    intent,
  };
  if seed.specs().is_empty() {
    bail!("{operation} accept names no check: give a check, or leave accept_intent true");
  }
  Ok(Some(seed))
}
pub(super) fn spawn_name_unavailable(name: &str, depth: u32) -> String {
  format!(
        "Agent name \"{name}\" is unavailable: an agent of that name already exists at depth {depth} under this parent"
    )
}
fn admission_failure(task_id: TaskId, state: &TaskState) -> Option<anyhow::Error> {
  let TaskState::Terminal { outcome } = state else {
    return None;
  };
  if let TaskOutcome::Failed { error, .. } | TaskOutcome::Faulted { error } = outcome {
    use eukhe_ai::utils::stream_failure::{StreamFailureError, StreamFailureInfo};
    use eukhe_types::input_origin::ChildFailure;

    if let Some(ChildFailure::Provider { kind }) = error
      .detail
      .as_ref()
      .and_then(|detail| eukhe_chord::json::from_json(detail).ok())
    {
      return Some(
        StreamFailureError {
          message: error.message.clone(),
          info: StreamFailureInfo {
            kind,
            ..StreamFailureInfo::unknown()
          },
        }
        .into(),
      );
    }
    Some(anyhow!("{}", error.message))
  } else if let TaskOutcome::Orphaned { reason } = outcome {
    Some(anyhow!("{reason}"))
  } else {
    Some(anyhow!(
      "RLM child task {task_id} ended before its child was created"
    ))
  }
}

pub(super) async fn wait_for_admission(
  harness: &Harness,
  conversation_id: ConversationId,
  task_id: TaskId,
) -> anyhow::Result<ChildRow> {
  let (changed, watch) = watch_children(harness, conversation_id).await?;
  let key = task_id.to_string();
  let outcome = loop {
    let mut state = read_children(harness, conversation_id, &cx()).await?;
    if let Some(row) = state
      .children
      .swap_remove(&key)
      .filter(|row| row.status() != ChildStatus::Spawning)
    {
      break Ok(row);
    }
    let record = harness.get_task(task_id, &cx()).await?;
    if let Some(failure) = record.and_then(|record| admission_failure(task_id, &record.state)) {
      break Err(failure);
    }
    tokio::select! {
        () = changed.notified() => {}
        settled = harness.wait_for_task(task_id, &cx()) => {
            settled?;
        }
    }
  };
  if let Some(watch) = watch {
    watch.stop().await;
  }
  outcome
}

fn optional_string_kwarg<'a>(
  kwargs: &'a Map<String, Value>,
  key: &str,
  operation: &str,
) -> anyhow::Result<Option<&'a str>> {
  optional(kwargs.get(key), Value::as_str, || {
    anyhow!("{operation} {key} must be a string")
  })
}
