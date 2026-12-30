use std::sync::Arc;

use crate::rlm_children::{durable_child_identities, ParentIdentity, SupervisorChildSessions};
use eukhe_chord::context::{Context, BACKGROUND_CONTEXT};
use eukhe_core::orchestration::children::{
  cancel_child, delete_inactive_child, list_children, read_max_depth_override,
  set_max_depth_override, DeleteChildOutcome, NoRlmChildren, RlmChildRecord, RlmSubagentHost,
};
use serde_json::{json, Value};

use crate::worker::{CommandResult, HostedSession, Worker};

fn cx() -> &'static Context {
  &BACKGROUND_CONTEXT
}

fn child_snapshot(record: &RlmChildRecord, parent_id: Option<&str>) -> Value {
  let entry = &record.entry;
  let mut snapshot = json!({
      "id": entry.rlm_child_id,
      "activeSessionId": entry.active_session_id,
      "sessionName": entry.session_name,
      "label": entry.label,
      "status": record.run_status,
      "durationMs": entry.duration_ms,
      "sessionDir": entry.session_dir,
  });
  if let Some(model) = &record.model {
    snapshot["model"] = json!(model);
  }
  if let Some(answer) = &entry.answer_preview {
    snapshot["answerPreview"] = json!(answer);
  }
  if let Some(parent_id) = parent_id {
    snapshot["parentId"] = json!(parent_id);
  }
  snapshot
}

/// # Errors
pub(crate) async fn rlm_child_snapshots(
  hosted: &HostedSession,
  parent_id: Option<&str>,
) -> anyhow::Result<Vec<Value>> {
  let main = hosted.main()?;
  let records = list_children(hosted.harness(), main.id(), cx()).await?;
  Ok(
    records
      .iter()
      .map(|record| child_snapshot(record, parent_id))
      .collect(),
  )
}

impl SupervisorChildSessions {
  pub(crate) fn bind_parent_session(&self, session: &Arc<eukhe_core::session::EukheSession>) {
    let parent = Arc::downgrade(session);
    self.set_parent_model_source(Arc::new(move || {
      let session = parent.upgrade();
      Box::pin(async move {
        let agent = session?.main().agent(cx()).await.ok()?;
        agent
          .model
          .map(|model| format!("{}/{}", model.provider, model.model_id))
      })
    }));
    let parent = Arc::downgrade(session);
    self.set_parent_cvar_family_source(Arc::new(move || {
      parent.upgrade().map_or_else(Vec::new, |session| {
        session.deps().settings.manager().cvars().family().to_vec()
      })
    }));
    let parent = Arc::downgrade(session);
    self.set_durable_children_source(Arc::new(move || {
      let session = parent.upgrade();
      Box::pin(async move {
        let Some(session) = session else {
          return Ok(Vec::new());
        };
        durable_child_identities(session.harness(), session.main().id(), cx()).await
      })
    }));
  }
}

impl Worker {
  pub(crate) fn rlm_subagent_host(
    &self,
    identity: ParentIdentity,
  ) -> Option<Arc<SupervisorChildSessions>> {
    if self.config.supervisor_socket_path.as_os_str().is_empty() {
      return None;
    }
    let host = Arc::new(SupervisorChildSessions::new(
      Arc::clone(&self.supervisor_link),
      self.config.agent_dir.clone(),
      self.config.active_session_id.clone(),
    ));
    host.set_identity(identity);
    let context_tree = Arc::clone(&self.context_tree);
    host.set_delete_notifier(Arc::new(move |child_id| {
      context_tree.invalidate_child(child_id);
    }));
    Some(host)
  }

  pub(crate) async fn handle_get_rlm_children(&self) -> CommandResult {
    let hosted = self.ready_session()?;
    let (event_sequence, parent_id) = {
      let core = self.core.lock().unwrap();
      (core.last_event_sequence, core.rlm_child_id.clone())
    };
    let children = rlm_child_snapshots(&hosted, parent_id.as_deref()).await?;
    Ok(Some(
      json!({ "children": children, "eventSequence": event_sequence }),
    ))
  }

  pub(crate) async fn handle_cancel_rlm_child(&self, payload: &Value) -> CommandResult {
    let hosted = self.ready_session()?;
    let Some(child_id) = payload.get("childId").and_then(Value::as_str) else {
      anyhow::bail!("cancel_rlm_child requires a childId");
    };
    let main = hosted.main()?;
    let cancelled = cancel_child(hosted.harness(), main.id(), child_id, cx()).await?;
    Ok(Some(json!({ "cancelled": cancelled.is_some() })))
  }

  pub(crate) async fn handle_delete_rlm_subagent(&self, payload: &Value) -> CommandResult {
    let hosted = self.ready_session()?;
    let Some(child_id) = payload.get("childId").and_then(Value::as_str) else {
      anyhow::bail!("delete_rlm_subagent requires a childId");
    };
    let host: Arc<dyn RlmSubagentHost> = hosted
      .deps()
      .children
      .clone()
      .unwrap_or_else(|| Arc::new(NoRlmChildren));
    let main = hosted.main()?;
    match delete_inactive_child(hosted.harness(), host.as_ref(), main.id(), child_id, cx()).await? {
      DeleteChildOutcome::Deleted(entry) => {
        self.context_tree.invalidate_child(&entry.rlm_child_id);
        Ok(Some(json!({ "deleted": true })))
      }
      DeleteChildOutcome::Running => Ok(Some(json!({ "deleted": false, "reason": "running" }))),
      DeleteChildOutcome::NotFound => Ok(Some(json!({ "deleted": false }))),
    }
  }

  pub(crate) async fn handle_set_rlm_max_depth(&self, payload: &Value) -> CommandResult {
    let hosted = self.ready_session()?;
    let Some(max_depth) = payload
      .get("maxDepth")
      .and_then(Value::as_u64)
      .and_then(|depth| u32::try_from(depth).ok())
    else {
      anyhow::bail!("RLM max depth must be a non-negative integer.");
    };
    let global = payload.get("global").and_then(Value::as_bool) == Some(true);
    let main = hosted.main()?;
    set_max_depth_override(hosted.harness(), main.id(), Some(max_depth), cx()).await?;
    let mut result = json!({ "maxDepth": max_depth, "source": "chat", "globalSaved": false });
    if global {
      let deps = hosted.deps();
      let mut settings =
        eukhe_core::resources::settings::SettingsManager::create(&deps.cwd, &deps.agent_dir);
      match settings
        .set_rlm_max_depth(u64::from(max_depth))
        .and_then(eukhe_core::resources::settings::Persisted::applied)
      {
        Ok(()) => result["globalSaved"] = json!(true),
        Err(error) => result["globalError"] = json!(format!("{error:#}")),
      }
    }
    Ok(Some(result))
  }

  pub(crate) async fn handle_get_rlm_max_depth_status(&self) -> CommandResult {
    let hosted = self.ready_session()?;
    let main = hosted.main()?;
    if let Some(max_depth) = read_max_depth_override(hosted.harness(), main.id(), cx()).await? {
      Ok(Some(json!({ "maxDepth": max_depth, "source": "chat" })))
    } else {
      Ok(Some(json!({
          "maxDepth": hosted.deps().role.rlm_max_depth,
          "source": "default",
      })))
    }
  }
}

#[cfg(test)]
mod tests;
