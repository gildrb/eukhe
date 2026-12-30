mod git_evidence;
#[cfg(test)]
mod tests;

use std::collections::HashMap;
use std::future::Future;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::Duration;

use eukhe_chord::context::Context;
use eukhe_durable::env::Utf8Decoder;
use eukhe_durable::harness::define::{define_extension, define_tool};
use eukhe_durable::harness::effects::EffectKind;
use eukhe_durable::harness::types::{
  Extension, ToolDiagnostic, ToolDiagnosticSeverity, ToolExecutionApi, ToolExecutionMode,
  ToolExecutionResult, ToolOutputChunk, ToolRegistration, ToolReplay,
};
use eukhe_durable::session::{SessionError, SessionResult};
use eukhe_durable::types::ConversationId;
use eukhe_platform::kill_point::kill_point;
use eukhe_shell::{End, Ran, Shell, Sink, StepRun, Steps, Stream};
use eukhe_types::effects::{EffectClass, RanEffect, RanKind};
use eukhe_types::job::{CellStatus, JobId};
use eukhe_types::pi_ai::JsonValue as PiJsonValue;
use eukhe_types::shell::ShellEffect;

use crate::execution::bounded_output::BoundedOutput;
use crate::execution::editor_permission::{self, EDITOR_REFUSED};
use crate::execution::kernel::manager::local_env;
use crate::execution::rlm::{aborted, call_aborted, session_env, with_diagnostics};
use crate::execution::tool_contract;
use crate::orchestration::child_workspace::{ChildWorkspace, TreeStamp};
use crate::orchestration::jobs::{self, Job, JobEvent, JobKind, JobResult, JobSpec, Wait};
use crate::session::HostDeps;

fn names_git(script: &str) -> bool {
  script
    .split(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | '/')))
    .any(|word| word.rsplit('/').next() == Some("git"))
}

pub(crate) struct CallSteps {
  deps: Arc<HostDeps>,
  conversation: ConversationId,
  call: String,
  tool_call: Option<String>,
  recorded: Mutex<Vec<RanEffect>>,
}

impl CallSteps {
  pub(crate) fn new(
    deps: Arc<HostDeps>,
    conversation: ConversationId,
    call: String,
    tool_call: Option<String>,
  ) -> Self {
    Self {
      deps,
      conversation,
      call,
      tool_call,
      recorded: Mutex::new(Vec::new()),
    }
  }

  fn recorded(&self) -> Vec<RanEffect> {
    self
      .recorded
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .clone()
  }
}

impl Steps for CallSteps {
  fn allows(
    &self,
    step: u64,
    command: &str,
    effects: eukhe_types::shell::ShellEffects,
  ) -> impl Future<Output = bool> + Send {
    editor_permission::allows(
      self.deps.editor_permission.clone(),
      format!("{}:{step}", self.call),
      self.tool_call.clone(),
      command.to_owned(),
      EffectClass::of_shell(effects),
    )
  }

  fn claim(&self, paths: Vec<PathBuf>) -> impl Future<Output = Result<(), String>> + Send {
    let claims = Arc::clone(&self.deps.claims);
    async move {
      tokio::task::spawn_blocking(move || claims.claim(&paths))
        .await
        .map_err(|error| format!("could not check write claims: {error}"))?
        .map_err(|error| format!("{error:#}"))
    }
  }

  fn ran(&self, ran: &StepRun) -> impl Future<Output = ()> + Send {
    let classes = EffectClass::of_shell(ran.effects);
    let draft = eukhe_bend::rules::irreversible::is_irreversible(&classes).then(|| {
      crate::execution::ran_effects::draft(
        &self.deps,
        &format!("{}:{}", self.call, ran.step),
        RanKind::ShellStep,
        ran.command.clone(),
        classes,
      )
    });
    async move {
      if let Some(draft) = draft {
        let recorded =
          crate::execution::ran_effects::record_effects(&self.deps, self.conversation, vec![draft])
            .await;
        self
          .recorded
          .lock()
          .unwrap_or_else(PoisonError::into_inner)
          .extend(recorded);
      }
    }
  }
}

pub const SHELL_EXTENSION: &str = "eukhe.shell";

pub(crate) const NAME: &str = "bash";

pub(crate) const VERSION: &str = "bash@1";

const DESCRIPTION: &str = "Run a bash script in the cwd. Steps: simple commands joined by `;`, \
newlines, `&&`, `||`, `|`, with redirections. Every step runs at once; a step that writes \
eukhe's own config and credentials, the session record or a check's protected files is refused \
and stops the script. A pipeline also stops before starting if another session has claimed \
a redirection or known command's output path. `git` commands that can run repo programs \
(status, diff, commit, ...) count \
as exec. cat, ls, head, tail, wc, echo, pwd, mkdir, rm, rmdir, touch, cp, mv, grep run in \
process; control flow, functions, subshells or `$(...)` run the whole script in bash as one exec \
step. A file you will edit: `read` it, since `edit` needs the `[path#TAG]` header `cat` does not \
print. No API keys or tokens in the environment. The result lists each step's exit status; \
output is bounded. A script outliving the blocking budget continues as a job; its end arrives as \
a `[job-settled]` message.";

struct Shown {
  written: u64,
  decoders: HashMap<(u64, Stream), Utf8Decoder>,
}

struct Transcript {
  bounded: BoundedOutput,
  shown: Mutex<Shown>,
  job: OnceLock<Job>,
  call: Option<Arc<dyn ToolExecutionApi>>,
}

impl Transcript {
  fn new(bounded: BoundedOutput, call: Option<Arc<dyn ToolExecutionApi>>) -> Self {
    Self {
      bounded,
      shown: Mutex::new(Shown {
        written: 0,
        decoders: HashMap::new(),
      }),
      job: OnceLock::new(),
      call,
    }
  }

  fn shown(&self) -> MutexGuard<'_, Shown> {
    self.shown.lock().unwrap_or_else(PoisonError::into_inner)
  }

  async fn push(&self, text: &str, part: bool) {
    if text.is_empty() {
      return;
    }
    if part {
      self.bounded.push_part(text).await;
    } else {
      self.bounded.push(text).await;
    }
    let (written, job) = {
      let mut shown = self.shown();
      let total = self.bounded.bytes();
      let written = total - shown.written;
      shown.written = total;
      (written, self.job.get().cloned())
    };
    match (job, &self.call) {
      (Some(job), _) => job.record(JobEvent::Output(written)),
      (None, Some(call)) => {
        let _ = call.output(ToolOutputChunk::Text(text), None);
      }
      (None, None) => {}
    }
  }

  async fn projection(&self) -> (String, Option<ToolDiagnostic>) {
    self.bounded.projection().await
  }
}

impl Sink for Transcript {
  async fn begin(&self, _step: u64, command: &str) {
    self.push(&format!("$ {command}\n"), true).await;
  }

  async fn output(&self, step: u64, stream: Stream, bytes: &[u8]) {
    let text = self
      .shown()
      .decoders
      .entry((step, stream))
      .or_default()
      .decode_chunk(bytes);
    self.push(&text, false).await;
  }

  async fn end(&self, step: u64, status: i32) {
    let rest: String = {
      let mut shown = self.shown();
      [Stream::Stdout, Stream::Stderr]
        .into_iter()
        .filter_map(|stream| shown.decoders.remove(&(step, stream)))
        .map(|mut decoder| decoder.finish())
        .collect()
    };
    self.push(&rest, false).await;
    if status != 0 {
      self
        .push(&format!("[step {step} exited {status}]\n"), true)
        .await;
    }
  }
}

struct AbortUnlessDetached(Option<tokio::task::AbortHandle>);

impl Drop for AbortUnlessDetached {
  fn drop(&mut self) {
    if let Some(task) = self.0.take() {
      task.abort();
    }
  }
}

#[must_use]
pub fn extension(deps: &Arc<HostDeps>) -> Arc<Extension> {
  let deps = Arc::clone(deps);
  let schema =
    crate::execution::tool_contract::parameters(1, [("script", eukhe_ai::typebox::Type::string())]);
  let mut registration = ToolRegistration::new(
    NAME,
    DESCRIPTION,
    schema,
    move |args: PiJsonValue, api: Arc<dyn ToolExecutionApi>, cx: Context| {
      let deps = Arc::clone(&deps);
      async move { execute(&deps, args, api, &cx).await }
    },
  );
  registration.execution_mode = Some(ToolExecutionMode::Sequential);
  registration.replay = Some(ToolReplay::Unsafe);
  registration.probe = Some(git_evidence::probe());
  registration.extra = Some(Arc::new(crate::execution::runner::Runner {
    caps: eukhe_types::shell::ShellEffects::of(&ShellEffect::ALL),
    gate: crate::execution::runner::Gate::EachStep,
  }));
  define_extension(Extension {
    tools: vec![define_tool(registration)],
    ..Extension::named(SHELL_EXTENSION)
  })
}

#[tracing::instrument(level = "debug", skip_all, fields(task = %api.task_id()))]
async fn execute(
  deps: &Arc<HostDeps>,
  args: PiJsonValue,
  api: Arc<dyn ToolExecutionApi>,
  cx: &Context,
) -> SessionResult<ToolExecutionResult> {
  let Some(script) = args.get("script").and_then(PiJsonValue::as_str) else {
    return Err(SessionError::error("bash needs a `script` string"));
  };
  let budget = deps.blocking_budget();
  let deadline = tokio::time::Instant::now() + budget;
  let cwd = deps.tool_cwd(api.agent(cx).await?.as_ref());
  let transcript = Arc::new(Transcript::new(
    deps.tool_output(api.as_ref()),
    Some(Arc::clone(&api)),
  ));
  if names_git(script) {
    if let Some(workspace) = ChildWorkspace::of_tree(&cwd) {
      if let Err(error) = workspace.git_view().await {
        transcript
          .push(&format!("[no git view of this copy: {error:#}]\n"), true)
          .await;
      }
    }
  }
  if let Some(record) = git_evidence::record(script, &cwd).await? {
    api.probe(record, cx).await?;
  }
  let workspace = cwd.clone();
  let paths =
    crate::execution::path_policy::call_policy(deps, Some(api.conversation_id()), &cwd, cx).await;
  let call_steps = Arc::new(CallSteps::new(
    Arc::clone(deps),
    api.conversation_id(),
    api.call_id().to_owned(),
    Some(api.call_id().to_owned()),
  ));
  let hold = deps.claims.hold();
  let mut running = {
    let env = local_env(&session_env(deps));
    let (script, transcript, call_steps) = (
      script.to_owned(),
      Arc::clone(&transcript),
      Arc::clone(&call_steps),
    );
    tokio::spawn(async move {
      Shell::new(cwd, env, "bash")
        .run(&script, &paths, &*call_steps, &*transcript)
        .await
    })
  };
  let mut abort_unless_detached = AbortUnlessDetached(Some(running.abort_handle()));
  let waited = tokio::select! {
      waited = jobs::wait_until(deadline, &mut running) => waited,
      () = call_aborted(cx) => {
          return Err(aborted(cx).unwrap_or_else(|| SessionError::error("aborted")));
      }
  };
  let ran = match waited {
    Wait::Settled(Ok(ran)) => ran,
    Wait::Settled(Err(error)) => {
      return Err(SessionError::error(format!(
        "the script's task failed: {error}"
      )))
    }
    Wait::Detached => {
      let before = TreeStamp::take(&workspace).await;
      let id = JobId::new(format!("shell-{}", uuid::Uuid::new_v4().simple()))
        .map_err(|error| SessionError::error(error.to_string()))?;
      let record = deps
        .jobs
        .record_start(id.clone(), JobKind::Shell, script.to_owned())
        .await?;
      abort_unless_detached.0 = None;
      let job = {
        let shown = transcript.shown();
        let job = deps.jobs.start(
          record,
          JobSpec {
            truncation: api.truncation(),
            written: shown.written,
            kill: {
              let task = running.abort_handle();
              Box::new(move |_| task.abort())
            },
          },
        );
        let _ = transcript.job.set(job.clone());
        job
      };
      let partial_transcript = Arc::clone(&transcript);
      let (snapshot_done, snapshot_ready) = tokio::sync::oneshot::channel::<()>();
      let sink = deps.job_settled.clone();
      let settled_id = id.clone();
      tokio::spawn(async move {
        let _hold = hold;
        let _ = snapshot_ready.await;
        let (status, event) = match running.await {
          Ok(ran) => {
            let code = settle(&ran, &transcript).await.unwrap_or(1);
            let status = if code == 0 {
              CellStatus::Ok
            } else {
              CellStatus::Error
            };
            (status, JobEvent::Exited(i64::from(code)))
          }
          Err(error) if error.is_cancelled() => {
            transcript
              .push("[killed: the job's kill stopped the script]\n", true)
              .await;
            (CellStatus::Killed, JobEvent::Killed)
          }
          Err(error) => {
            transcript
              .push(&format!("[the script's task failed: {error}]\n"), true)
              .await;
            (CellStatus::Error, JobEvent::Exited(1))
          }
        };
        transcript
          .push(
            &crate::execution::ran_effects::tool_notes(&call_steps.recorded()),
            true,
          )
          .await;
        if let Some(drift) = before
          .drift(&TreeStamp::take(&workspace).await)
          .text("the job")
        {
          transcript.push(&format!("[{drift}]\n"), true).await;
        }
        let (text, bounded) = transcript.projection().await;
        let output = with_diagnostics(text, bounded.as_slice());
        tracing::debug!(job = %settled_id, status = status.label(), "detached script settled");
        job.settle(JobResult { status, output }, sink.as_ref());
        job.record(event);
      });
      let (partial, bounded) = partial_transcript.projection().await;
      let _ = snapshot_done.send(());
      return Ok(detached_result(&id, budget, partial, bounded));
    }
  };
  kill_point(EffectKind::Tool.name(), "ran");
  let refused = settle(&ran, &transcript).await.is_none();
  transcript
    .push(
      &crate::execution::ran_effects::tool_notes(&call_steps.recorded()),
      true,
    )
    .await;
  let (text, bounded) = transcript.projection().await;
  let steps: Vec<serde_json::Value> = ran
    .steps
    .iter()
    .map(|step| {
      serde_json::json!({
          "step": step.step,
          "command": step.command,
          "effects": step.effects,
          "status": step.status,
      })
    })
    .collect();
  let end = match &ran.end {
    End::Finished { status } => serde_json::json!({ "kind": "finished", "status": status }),
    End::Exited { status } => serde_json::json!({ "kind": "exited", "status": status }),
    End::Refused {
      step,
      command,
      effects,
      own,
    } => serde_json::json!({
        "kind": "refused",
        "step": step,
        "command": command,
        "effects": effects,
        "own": own.path,
    }),
    End::Rejected {
      step,
      command,
      effects,
    } => serde_json::json!({
        "kind": "rejected",
        "step": step,
        "command": command,
        "effects": effects,
    }),
    End::Unclaimed { step, reason } => serde_json::json!({
        "kind": "unclaimed",
        "step": step,
        "reason": reason,
    }),
  };
  let details = serde_json::json!({ "version": VERSION, "steps": steps, "end": end });
  Ok(ToolExecutionResult {
    is_error: Some(refused),
    diagnostics: bounded.map(|diagnostic| vec![diagnostic]),
    ..tool_contract::result(text, [], details)
  })
}

async fn settle(ran: &Ran, transcript: &Transcript) -> Option<i32> {
  let message = match &ran.end {
        End::Finished { status } | End::Exited { status } => return Some(*status),
        End::Refused {
            step,
            command,
            effects,
            own,
        } => format!(
            "[stopped at step {step} ({}): `{command}` and the steps after it did not run: {own}.]\n",
            effects.names(),
        ),
        End::Rejected {
            step,
            command,
            effects,
        } => format!(
            "[stopped at step {step} ({}): `{command}` and the steps after it did not run: {EDITOR_REFUSED}.]\n",
            effects.names(),
        ),
        End::Unclaimed { step, reason } => format!(
            "[stopped before step {step}: the pipeline and later steps did not run: {reason}]\n"
        ),
    };
  transcript.push(&message, true).await;
  None
}

fn detached_result(
  job: &JobId,
  budget: Duration,
  partial: String,
  bounded: Option<ToolDiagnostic>,
) -> ToolExecutionResult {
  let budget_ms = u64::try_from(budget.as_millis()).unwrap_or(u64::MAX);
  let mut diagnostics: Vec<ToolDiagnostic> = bounded.into_iter().collect();
  diagnostics.push(ToolDiagnostic {
    severity: ToolDiagnosticSeverity::Info,
    code: Some("detached".to_owned()),
    message: format!(
      "The script outlived the {budget_ms} ms blocking budget and continues as job {job}. \
             Its result arrives on its own as a \
             [job-settled job:{job}] message: never poll. Do the work that does not need this \
             result and edits no file it reads (a check judges only the tree it ran on); \
             `await jobs.wait(\"{job}\")` only when nothing else can proceed."
    ),
    omitted: None,
    artifact: None,
    lines: None,
  });
  let details = serde_json::json!({
      "version": VERSION,
      "status": "detached",
      "job": { "id": job.as_str(), "kind": JobKind::Shell.name() },
      "budgetMs": budget_ms,
  });
  ToolExecutionResult {
    is_error: Some(false),
    diagnostics: Some(diagnostics),
    ..tool_contract::result(partial, [], details)
  }
}
