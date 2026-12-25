use std::sync::Arc;

use crate::rlm_children::{durable_child_identities, ParentIdentity, SupervisorChildSessions};
use eukhe_chord::context::{Context, BACKGROUND_CONTEXT};
use eukhe_core::durable::children::{
  cancel_child, delete_inactive_child, list_children, read_max_depth_override,
  set_max_depth_override, DeleteChildOutcome, NoRlmChildren, RlmChildRecord, RlmSubagentHost,
};
use serde_json::{json, Value};

use crate::worker::{lock_core, CommandResult, HostedSession, Worker};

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

impl Worker {
  pub(crate) fn rlm_subagent_host(
    &self,
    identity: ParentIdentity,
  ) -> Option<Arc<dyn RlmSubagentHost>> {
    if self.config.supervisor_socket_path.as_os_str().is_empty() {
      return None;
    }
    let host = self.rlm_children.get_or_init(|| {
      let host = Arc::new(SupervisorChildSessions::new(
        Arc::new(crate::supervisor_link::SupervisorLink::new(
          self.config.supervisor_socket_path.clone(),
        )),
        self.config.agent_dir.clone(),
        self.config.active_session_id.clone(),
      ));
      let session = self.session.clone();
      host.set_parent_model_source(Arc::new(move || {
        let hosted = session.get();
        Box::pin(async move {
          let agent = hosted?.main().ok()?.agent(cx()).await.ok()?;
          agent
            .model
            .map(|model| format!("{}/{}", model.provider, model.model_id))
        })
      }));
      let core = Arc::clone(&self.core);
      host.set_parent_name_source(Arc::new(move || {
        lock_core(&core)
          .session_name
          .clone()
          .filter(|name| !name.is_empty())
      }));
      let session = self.session.clone();
      host.set_parent_cvar_family_source(Arc::new(move || {
        session.get().map_or_else(Vec::new, |hosted| {
          hosted.deps().settings.manager().cvars().family().to_vec()
        })
      }));
      let session = self.session.clone();
      host.set_durable_children_source(Arc::new(move || {
        let hosted = session.get();
        Box::pin(async move {
          match hosted {
            Some(hosted) => {
              let main = hosted.main()?;
              durable_child_identities(hosted.harness(), main.id(), cx()).await
            }
            None => Ok(Vec::new()),
          }
        })
      }));
      let context_tree = Arc::clone(&self.context_tree);
      host.set_delete_notifier(Arc::new(move |child_id| {
        context_tree.invalidate_child(child_id);
      }));
      host
    });
    host.set_identity(identity);
    Some(Arc::clone(host) as Arc<dyn RlmSubagentHost>)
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
      let mut settings = eukhe_core::settings::SettingsManager::create(&deps.cwd, &deps.agent_dir);
      match settings
        .set_rlm_max_depth(u64::from(max_depth))
        .and_then(eukhe_core::settings::Persisted::applied)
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
