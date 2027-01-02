use eukhe_core::orchestration::children as durable;

use super::{
  anyhow, json, now_ms, ChildReceipt, Context, DaemonCommand, DaemonSessionLifecycle, Duration,
  Map, ParentIdentity, Path, PathBuf, Result, SupervisorChildSessionsInner, Value,
  CREATE_TIMEOUT_MS, IDLE_WAIT_GRACE_MS, RLM_CONFIRM, RLM_SUBMISSION, RUNTIME_METADATA_PROMPT_MAX,
  STATE_TIMEOUT_MS, WATCH_SETTLE_GRACE_MS,
};

pub(super) struct CreatedChild {
  pub(super) active_session_id: String,
  pub(super) session_name: Option<String>,
}

impl CreatedChild {
  fn from_summary(summary: &Value) -> Result<Self> {
    let Some(active_session_id) = summary
      .get("activeSessionId")
      .or_else(|| summary.get("id"))
      .and_then(Value::as_str)
      .filter(|id| !id.is_empty())
    else {
      return Err(::core::convert::Into::into(anyhow!(
        "supervisor returned a session summary without an id"
      )));
    };
    Ok(Self {
      active_session_id: active_session_id.to_string(),
      session_name: summary
        .get("sessionName")
        .and_then(Value::as_str)
        .map(str::to_string),
    })
  }
}

pub(super) struct ChildFacts {
  pub(super) busy: bool,
  pub(super) paused: bool,
}

impl SupervisorChildSessionsInner {
  pub(super) async fn create_child(
    &self,
    request: &durable::RlmChildSpawnRequest,
    identity: &ParentIdentity,
    model: &str,
    cwd: &str,
    session_dir: &Path,
    session_path: Option<&Path>,
  ) -> Result<CreatedChild> {
    let mut metadata = json!({
        "kind": "subagent",
        "rlmChildId": request.child.rlm_child_id,
        "parentActiveSessionId": self.parent_active_session_id,
        "rlmDepth": request.depth,
        "createdAt": now_ms(),
        "worker": request.worker,
    });
    if let (Some(place), Some(fields)) = (&request.tree, metadata.as_object_mut()) {
      if let Value::Object(keys) = serde_json::to_value(place)? {
        fields.extend(keys);
      }
    }
    let mut config = json!({
        "cwd": cwd,
        "sessionDir": session_dir.to_string_lossy(),
        "rlmDepth": request.depth,
        "rlmMaxDepth": request.max_depth,
        "sessionId": request.child.session_id,
    });
    if let Some(session_id) = &identity.session_id {
      metadata["parentSessionId"] = json!(session_id);
    }
    if let Some(parent_file) = &identity.session_file {
      metadata["parentSessionFile"] = json!(parent_file);
    }
    if request.prompt.len() <= RUNTIME_METADATA_PROMPT_MAX {
      metadata["prompt"] = json!(request.prompt);
    }
    if let Some((provider, id)) = model.split_once('/') {
      config["provider"] = json!(provider);
      config["model"] = json!(id);
      metadata["model"] = json!({ "provider": provider, "modelId": id });
    } else {
      config["model"] = json!(model);
    }
    if let Some(thinking) = request.thinking.as_ref().or(identity.thinking.as_ref()) {
      config["thinking"] = json!(thinking);
    }
    if let Some(parent_file) = &identity.session_file {
      config["parentSessionPath"] = json!(parent_file);
    }
    if let Some(request_id) = &request.spawned_by_request_id {
      config["spawnedByRequestId"] = json!(request_id);
    }
    if let Some(acceptance) = &request.acceptance {
      config["acceptance"] = serde_json::to_value(acceptance)?;
    }
    if let Some(script) = &identity.child_script {
      config["script"] = json!(script);
      config["childScript"] = json!(script);
    }
    let family = self
      .parent_cvar_family
      .lock()
      .unwrap_or_else(std::sync::PoisonError::into_inner)
      .clone();
    if let Some(family) = family {
      config["cvarFamily"] = serde_json::to_value(family())?;
    }
    let create = DaemonCommand::Create {
      id: None,
      session_path: session_path.map(|path| path.to_string_lossy().into_owned()),
      continue_recent: None,
      no_session: None,
      name: Some(request.name.clone()),
      config: Some(config),
      runtime_metadata: Some(metadata),
      lifecycle: Some(DaemonSessionLifecycle::Resident),
      env: None,
      launch_env: None,
      rest: Map::default(),
    };
    let summary = self
      .command(&create, CREATE_TIMEOUT_MS)
      .await
      .with_context(|| format!("spawn RLM child session {}", request.child.rlm_child_id))?;
    CreatedChild::from_summary(&summary)
  }

  pub(super) async fn child_busy(&self, active_session_id: &str) -> Result<bool> {
    Ok(self.child_facts(active_session_id).await?.busy)
  }

  pub(super) async fn child_facts(&self, active_session_id: &str) -> Result<ChildFacts> {
    let command = DaemonCommand::GetState {
      id: None,
      active_session_id: active_session_id.to_string(),
      rest: Map::default(),
    };
    let state = self.command(&command, STATE_TIMEOUT_MS).await?;
    let flag = |name: &str| state.get(name).and_then(Value::as_bool).unwrap_or(false);
    Ok(ChildFacts {
      busy: flag("isStreaming")
        || flag("hasRunningSubagents")
        || state
          .get("sessionActions")
          .and_then(|actions| actions.get("queuedCount"))
          .and_then(Value::as_u64)
          .unwrap_or(0)
          > 0,
      paused: flag("isPaused"),
    })
  }

  async fn child_outcome(
    &self,
    active_session_id: &str,
    confirm: Option<&str>,
  ) -> Result<(durable::RlmChildOutcome, Option<ChildReceipt>)> {
    let mut rest = Map::new();
    if let Some(session) = confirm {
      rest.insert(RLM_CONFIRM.to_owned(), Value::from(session));
    }
    let command = DaemonCommand::GetRunOutcome {
      id: None,
      active_session_id: active_session_id.to_string(),
      rest,
    };
    let mut outcome = self.command(&command, STATE_TIMEOUT_MS).await?;
    let confirmed = outcome
      .as_object_mut()
      .and_then(|object| object.remove(RLM_SUBMISSION))
      .and_then(|receipt| serde_json::from_value(receipt).ok());
    let state = serde_json::from_value(outcome)
      .with_context(|| format!("read RLM child {active_session_id}'s run outcome"))?;
    Ok((state, confirmed))
  }

  async fn wait_for_child(
    &self,
    active_session_id: &str,
    timeout_ms: u64,
    confirm: Option<&str>,
  ) -> Option<ChildReceipt> {
    if timeout_ms == 0 {
      return None;
    }
    let mut rest = Map::from_iter([("waitForBackgroundJobs".to_owned(), json!(true))]);
    if let Some(session) = confirm {
      rest.insert(RLM_CONFIRM.to_owned(), Value::from(session));
    }
    let command = DaemonCommand::WaitForIdle {
      id: None,
      active_session_id: active_session_id.to_string(),
      wait_for_rlm_quiescence: Some(true),
      rest,
    };
    let data = self
      .command(&command, timeout_ms.saturating_add(IDLE_WAIT_GRACE_MS))
      .await
      .ok()?;
    serde_json::from_value(data).ok()
  }

  pub(super) async fn observe_child(
    &self,
    selector: &str,
    request: &durable::RlmChildWaitRequest,
    spawned: bool,
  ) -> Result<durable::RlmChildOutcome> {
    let session = spawned.then_some(request.session_id.as_str());
    let waited = self
      .wait_for_child(selector, request.timeout_ms, session)
      .await;
    let (first, _) = self.child_outcome(selector, None).await?;
    if matches!(first, durable::RlmChildOutcome::Running { .. }) {
      return Ok(first);
    }
    if waited.is_some() && matches!(first, durable::RlmChildOutcome::Answered { .. }) {
      let (second, confirmed) = self.child_outcome(selector, session).await?;
      if confirmed == waited && first == second {
        return Ok(second);
      }
    }
    tokio::time::sleep(Duration::from_millis(WATCH_SETTLE_GRACE_MS)).await;
    Ok(self.child_outcome(selector, None).await?.0)
  }
}

pub(super) fn running_display(
  session_dir: &Path,
  child_id: &str,
) -> Option<crate::rlm_ledger::RlmSubagentDisplayEntry> {
  crate::rlm_ledger::read_rlm_subagent_display(session_dir).filter(|display| {
    display.child_id == child_id && display.status == crate::rlm_ledger::DisplayStatus::Running
  })
}

pub(super) async fn complete_child_display(session_dir: PathBuf, child_id: String) {
  let completed = tokio::task::spawn_blocking(move || {
    let Some(mut display) = running_display(&session_dir, &child_id) else {
      return Ok(());
    };
    display.status = crate::rlm_ledger::DisplayStatus::Completed;
    crate::rlm_ledger::write_rlm_subagent_display(&display).map(|_| ())
  })
  .await
  .unwrap_or_else(|error| Err(anyhow!(error)));
  if let Err(error) = completed {
    eprintln!("eukhe-daemon: RLM child display completion failed: {error:#}");
  }
}
