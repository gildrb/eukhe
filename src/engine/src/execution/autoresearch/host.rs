use std::sync::{Arc, Weak};
use std::time::Duration;

use anyhow::{bail, Context as _};
use eukhe_bend::rules::autoresearch::{Direction, Mode, Status};
use eukhe_chord::context::BACKGROUND_CONTEXT;
use eukhe_durable::types::ConversationId;
use futures::FutureExt;
use serde_json::Value;

use super::ops::{InitArgs, LogArgs, Reply};
use super::runner::RunGate;
use super::Autoresearch;
use crate::execution::kernel::manager::local_env;
use crate::execution::rlm::session_env;
use crate::execution::shell::CallSteps;
use crate::orchestration::autonomous::config::AgentAutonomousConfig;
use crate::orchestration::autonomous::{
  autonomous_state, set_internal_autonomous, AutonomousChange, AutonomousDocState,
};
use crate::session::{HostCall, HostDeps};

pub(crate) const CONTINUATION: &str = "Autoresearch mode is on: continue the experiment loop. \
First call `await autoresearch.state()`: it holds the goal, the runs, the best result, a pending \
run and your notes, and it says when the mode is off (then stop and report to the user). Log a \
pending run before you run again. Then make the next coherent experiment, run it, and log it. \
Keep going until the iteration cap or the user stops you. Preserve correctness; never game the \
benchmark.";

const DEFAULT_TIMEOUT: Duration = Duration::from_mins(10);

#[derive(Debug, Clone, Copy)]
enum Request {
  Init,
  Run,
  Trials,
  Log,
  Flag,
  Notes,
  State,
  Stop,
}

pub(crate) fn of(deps: &Arc<HostDeps>) -> Autoresearch {
  let weak = Arc::downgrade(deps);
  Autoresearch::new(
    &deps.agent_dir,
    deps.cwd.clone(),
    Arc::new(move || gate(&weak)),
  )
}

fn gate(deps: &Weak<HostDeps>) -> RunGate {
  match deps.upgrade() {
    Some(deps) => RunGate {
      env: local_env(&session_env(&deps)),
      paths: crate::execution::path_policy::session_policy(
        &deps.agent_dir,
        &deps.settings,
        &deps.cwd,
        &[],
      ),
    },
    None => RunGate {
      env: std::collections::HashMap::new(),
      paths: eukhe_platform::path_policy::resolve_policy(
        Vec::new(),
        Vec::new(),
        Vec::new(),
        Vec::new(),
      ),
    },
  }
}

pub(crate) fn register_host_requests(deps: &Arc<HostDeps>) {
  for (name, request) in [
    ("autoresearch.init", Request::Init),
    ("autoresearch.run", Request::Run),
    ("autoresearch.trials", Request::Trials),
    ("autoresearch.log", Request::Log),
    ("autoresearch.flag", Request::Flag),
    ("autoresearch.notes", Request::Notes),
    ("autoresearch.state", Request::State),
    ("autoresearch.stop", Request::Stop),
  ] {
    let weak = Arc::downgrade(deps);
    deps.host_requests.register(
      name,
      Arc::new(move |call: HostCall| {
        let weak = Weak::clone(&weak);
        async move {
          let deps = weak
            .upgrade()
            .context("the session ended before the request could be served")?;
          handle(&deps, request, call).await
        }
        .boxed()
      }),
    );
  }
}

#[tracing::instrument(skip_all, fields(request = ?request))]
async fn handle(deps: &Arc<HostDeps>, request: Request, call: HostCall) -> anyhow::Result<Value> {
  let lab = of(deps);
  let data = &call.data;
  let conversation = if let Some(api) = &call.call {
    api.conversation_id()
  } else {
    deps.harness.root().context("the Harness is closed")?.id()
  };
  let reply = match request {
    Request::Init => lab.init(init_args(data)?).await?,
    Request::Trials => {
      let payload = data["batch"].as_str().context("missing trial batch")?;
      let harness = deps.harness.require()?;
      let mode =
        crate::orchestration::workflow::swarm::state(&harness, conversation, &BACKGROUND_CONTEXT)
          .await?;
      let width = if mode.width().is_some() {
        mode
          .limits(
            eukhe_types::workflow::WorkflowSize::Large,
            deps.settings.manager().get_subagent_max_concurrency(),
          )
          .concurrency
      } else {
        1
      };
      let steps = run_steps(deps, &call, conversation);
      let screening = lab.trials(payload, &steps, width as usize);
      return if let Some(signal) = &call.signal {
        tokio::select! {
          biased;
          () = signal.cancelled() => bail!("trial batch cancelled"),
          result = screening => result,
        }
      } else {
        screening.await
      };
    }
    Request::Run => {
      let timeout = optional(data, "timeout_s")
        .map(|value| {
          value
            .as_f64()
            .filter(|seconds| seconds.is_finite() && *seconds > 0.0)
            .map(Duration::from_secs_f64)
            .context("autoresearch.run timeout_s must be a positive number")
        })
        .transpose()?
        .unwrap_or(DEFAULT_TIMEOUT);
      lab
        .run(timeout, Arc::new(run_steps(deps, &call, conversation)))
        .await?
    }
    Request::Log => lab.log(log_args(data)?).await?,
    Request::Flag => {
      let (run, reason) = flag(data)?;
      lab.flag(run, reason).await?
    }
    Request::Notes => {
      lab
        .notes(
          optional_text(data, "body")?.map(str::to_owned),
          optional_text(data, "idea")?.map(str::to_owned),
        )
        .await?
    }
    Request::State => lab.state().await?,
    Request::Stop => lab.stop().await?,
  };
  follow_mode(deps, conversation, &reply).await?;
  Ok(reply.value)
}

fn run_steps(deps: &Arc<HostDeps>, call: &HostCall, conversation: ConversationId) -> CallSteps {
  let tool_call = call.call.as_ref().map(|api| api.call_id().to_owned());
  let name = format!(
    "{}:autoresearch-{}",
    tool_call.as_deref().unwrap_or("kernel"),
    uuid::Uuid::new_v4().simple()
  );
  CallSteps::new(Arc::clone(deps), conversation, name, tool_call)
}

pub(crate) async fn follow_mode(
  deps: &Arc<HostDeps>,
  conversation: ConversationId,
  reply: &Reply,
) -> anyhow::Result<()> {
  let cx = BACKGROUND_CONTEXT.clone();
  let harness = deps.harness.require()?;
  let current = autonomous_state(&harness, conversation, &cx).await?;
  let running = ours(&current);
  let change = match reply.mode {
    Mode::On if reply.started && !current.enabled => Some(AutonomousChange::On(continuation())),
    Mode::Off if running => Some(AutonomousChange::Off),
    Mode::On | Mode::Off => None,
  };
  if let Some(change) = change {
    set_internal_autonomous(&harness, &deps.budget, conversation, change, &cx).await?;
  }
  Ok(())
}

pub(crate) fn ours(state: &AutonomousDocState) -> bool {
  state.enabled && state.continuation_prompt == CONTINUATION
}

fn continuation() -> AgentAutonomousConfig {
  AgentAutonomousConfig {
    enabled: Some(true),
    continuation_prompt: Some(CONTINUATION.to_owned()),
    ..AgentAutonomousConfig::default()
  }
}

fn text<'a>(data: &'a Value, key: &str) -> anyhow::Result<&'a str> {
  data
    .get(key)
    .and_then(Value::as_str)
    .with_context(|| format!("autoresearch: `{key}` must be a string"))
}

fn optional<'a>(data: &'a Value, key: &str) -> Option<&'a Value> {
  data.get(key).filter(|value| !value.is_null())
}

fn optional_text<'a>(data: &'a Value, key: &str) -> anyhow::Result<Option<&'a str>> {
  optional(data, key)
    .map(|value| {
      value
        .as_str()
        .with_context(|| format!("autoresearch: `{key}` must be a string or None"))
    })
    .transpose()
}

fn items<'a>(data: &'a Value, key: &str, expected: &str) -> anyhow::Result<&'a [Value]> {
  let Some(value) = optional(data, key) else {
    return Ok(&[]);
  };
  value
    .as_array()
    .map(Vec::as_slice)
    .with_context(|| format!("autoresearch: `{key}` must be a list of {expected}"))
}

fn texts(data: &Value, key: &str) -> anyhow::Result<Vec<String>> {
  items(data, key, "strings")?
    .iter()
    .map(|item| {
      item
        .as_str()
        .map(str::to_owned)
        .with_context(|| format!("autoresearch: `{key}` must hold strings"))
    })
    .collect()
}

fn run_id(value: &Value, key: &str) -> anyhow::Result<u32> {
  value
    .as_u64()
    .and_then(|run| u32::try_from(run).ok())
    .with_context(|| format!("autoresearch: `{key}` must be a run number"))
}

fn init_args(data: &Value) -> anyhow::Result<InitArgs> {
  Ok(InitArgs {
    name: text(data, "name")?.to_owned(),
    metric: text(data, "metric")?.to_owned(),
    goal: optional_text(data, "goal")?.map(str::to_owned),
    unit: optional_text(data, "unit")?.unwrap_or_default().to_owned(),
    direction: match optional_text(data, "direction")? {
      None | Some("lower") => Direction::Lower,
      Some("higher") => Direction::Higher,
      Some(other) => {
        bail!("autoresearch: direction must be \"lower\" or \"higher\", not {other:?}")
      }
    },
    secondary: texts(data, "secondary")?,
    scope: texts(data, "scope")?,
    off_limits: texts(data, "off_limits")?,
    constraints: texts(data, "constraints")?,
    max_iterations: optional(data, "max_iterations")
      .map(|value| run_id(value, "max_iterations"))
      .transpose()?,
    new_segment: data
      .get("new_segment")
      .and_then(Value::as_bool)
      .unwrap_or(false),
  })
}

fn log_args(data: &Value) -> anyhow::Result<LogArgs> {
  let value = text(data, "status")?;
  let Some(status) = Status::parse(value) else {
    bail!(
            "autoresearch: status must be \"keep\", \"discard\", \"crash\" or \"checks_failed\", not {value:?}"
        );
  };
  let flags = items(data, "flag_runs", "{run, reason}")?
    .iter()
    .map(flag)
    .collect::<anyhow::Result<_>>()?;
  Ok(LogArgs {
    status,
    description: text(data, "description")?.to_owned(),
    justification: optional_text(data, "justification")?.map(str::to_owned),
    flags,
  })
}

fn flag(data: &Value) -> anyhow::Result<(u32, String)> {
  let run = data
    .get("run")
    .context("autoresearch: a flag needs `run`")?;
  Ok((run_id(run, "run")?, text(data, "reason")?.to_owned()))
}
