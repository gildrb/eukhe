use std::sync::Arc;

use anyhow::{anyhow, Result};
use eukhe_types::daemon::{AgentMessageAudience, DaemonCommand, DaemonWorkerCommand};
use serde_json::{json, Map, Value};

use crate::headless_parent::HeadlessTarget;
use crate::protocol::{response_failure, response_success, DaemonResponse};
use crate::supervisor::registry::ResidentWorker;
use crate::supervisor::Supervisor;
use crate::transport::backpressure::RouteAdmission;

const MESSAGE_ROUTE_TIMEOUT_MS: u64 = 30_000;

enum Route<Parent> {
  Worker(Arc<ResidentWorker>),
  Headless(Parent),
}

impl Supervisor {
  pub(crate) async fn handle_send_message(
    self: &Arc<Self>,
    command_id: &str,
    client_id: &str,
    command: &DaemonCommand,
  ) -> DaemonResponse {
    (self.route_message(client_id, command).await).map_or_else(
      |error| response_failure(Some(command_id), "send_message", &error, None),
      |data| response_success(Some(command_id), "send_message", data),
    )
  }

  async fn route_message(
    self: &Arc<Self>,
    client_id: &str,
    command: &DaemonCommand,
  ) -> Result<Option<Value>, String> {
    let DaemonCommand::SendMessage {
      target_active_session_id,
      message,
      from_active_session_id,
      delivery_mode,
      audience,
      worker_token,
      ..
    } = command
    else {
      return Err("invalid command".to_owned());
    };
    let audience = audience.unwrap_or(AgentMessageAudience::Family);
    let detailed = |error: anyhow::Error| format!("{error:#}");
    let unknown = || format!("Unknown active session: {target_active_session_id}");
    let self_target = "Agent messaging cannot target the sending session";
    let source = if let Some(id) = from_active_session_id {
      Some(if let Ok(resident) = self.resolve_session(id).await {
        Route::Worker(resident)
      } else {
        Route::Headless(
          self
            .headless_parents
            .sender(id)
            .ok_or_else(|| format!("Unknown active session: {id}"))?,
        )
      })
    } else {
      None
    };
    let kin = match audience {
      AgentMessageAudience::Peer => {
        let denied = "Worker authentication failed";
        let (Some(Route::Worker(resident)), Some(token)) = (&source, worker_token.as_deref())
        else {
          return Err(denied.to_owned());
        };
        let Some(requester) = self.registry.find_by_token(token).await else {
          return Err(::core::convert::Into::into(denied));
        };
        if !Arc::ptr_eq(resident, &requester) {
          return Err(denied.to_owned());
        }
        None
      }
      AgentMessageAudience::Family => match &source {
        Some(Route::Worker(resident)) => Some(self.kin_view(resident).await.map_err(detailed)?),
        Some(Route::Headless(parent)) => Some(
          self
            .kin_view_of(parent.session_file.as_deref(), &parent.session_id)
            .await
            .map_err(detailed)?,
        ),
        None => None,
      },
    };
    let mut source_summary: Option<Value> = None;
    let target: Route<HeadlessTarget> = if let Some(parent) =
      self.headless_parents.target(target_active_session_id)
    {
      if audience == AgentMessageAudience::Peer {
        return Err(unknown());
      }
      if matches!(&source, Some(Route::Headless(sender)) if sender.session_id == parent.session_id)
      {
        return Err(self_target.to_owned());
      }
      if let Some(kin) = &kin {
        kin.admit(
          parent.session_file.as_deref(),
          &parent.session_id,
          target_active_session_id,
        )?;
      }
      Route::Headless(parent)
    } else {
      let resident = match self.resolve_session(target_active_session_id).await {
        Ok(resident) => resident,
        Err(_) if audience == AgentMessageAudience::Peer => return Err(unknown()),
        Err(error) => {
          let wake_source = if let Some(Route::Worker(sender)) = &source {
            let summary = self.source_worker_summary(sender).await.map_err(detailed)?;
            let summary: &Value = source_summary.insert(summary);
            Some((sender, summary))
          } else {
            None
          };
          match self
            .wake_saved_target(
              &error,
              target_active_session_id,
              wake_source,
              kin.as_ref(),
              /*script*/ None,
            )
            .await
          {
            WakeOutcome::Woken(resident) => resident,
            WakeOutcome::Unknown => return Err(unknown()),
            WakeOutcome::Failed(error) => return Err(error),
          }
        }
      };
      if matches!(&source, Some(Route::Worker(sender)) if Arc::ptr_eq(sender, &resident)) {
        return Err(self_target.to_owned());
      }
      if audience == AgentMessageAudience::Peer {
        self
          .require_available_worker_client(&resident)
          .await
          .map_err(|error| error.to_string())?;
      }
      if let Some(kin) = &kin {
        let file = resident.descriptor.lock().await.session_file.clone();
        kin.admit(
          file.as_deref().map(std::path::Path::new),
          &resident.worker_id,
          target_active_session_id,
        )?;
      }
      Route::Worker(resident)
    };
    let sender = match &source {
      Some(Route::Worker(source)) => {
        let summary = if let Some(summary) = source_summary {
          summary
        } else {
          self.source_worker_summary(source).await.map_err(detailed)?
        };
        sender_endpoint_from_summary(&summary, client_id)
      }
      Some(Route::Headless(parent)) => sender_endpoint_from_summary(&parent.summary, client_id),
      None => json!({ "clientId": client_id }),
    };
    let payload = |target_active_session_id| {
      serde_json::to_value(DaemonWorkerCommand::WorkerDeliverMessage {
        id: None,
        target_active_session_id,
        message: message.clone(),
        sender,
        delivery_mode: delivery_mode.clone(),
        audience: crate::transport::peer_client::audience_field(audience),
        rest: Map::default(),
      })
      .map_err(|error| format!("invalid delivery command: {error}"))
    };
    match target {
      Route::Headless(parent) => self
        .deliver_to_headless_parent(
          &parent,
          payload(parent.session_id.clone())?,
          std::time::Duration::from_millis(MESSAGE_ROUTE_TIMEOUT_MS),
        )
        .await
        .map(Some)
        .map_err(|error| error.to_string()),
      Route::Worker(resident) => {
        let response = self
          .route_command_typed(
            &resident,
            "worker_deliver_message",
            payload(resident.worker_id.clone())?,
            MESSAGE_ROUTE_TIMEOUT_MS,
            RouteAdmission::SupervisorInternal,
          )
          .await
          .map_err(detailed)?;
        if response.success {
          Ok(response.data)
        } else {
          Err(
            response
              .error
              .unwrap_or_else(|| "delivery failed".to_owned()),
          )
        }
      }
    }
  }

  async fn source_worker_summary(&self, resident: &Arc<ResidentWorker>) -> Result<Value> {
    let state = self
      .route_command_typed(
        resident,
        "get_state",
        json!({}),
        MESSAGE_ROUTE_TIMEOUT_MS,
        RouteAdmission::Control,
      )
      .await?;
    if !state.success {
      return Err(anyhow!(
        "{}",
        state
          .error
          .unwrap_or_else(|| "source state unavailable".to_string())
      ));
    }
    state
      .data
      .ok_or_else(|| anyhow!("source session state unavailable"))
  }

  pub(crate) async fn wake_saved_target(
    self: &Arc<Self>,
    resolve_error: &anyhow::Error,
    selector: &str,
    source: Option<(&Arc<ResidentWorker>, &Value)>,
    kin: Option<&crate::transport::kin_gate::KinView>,
    script: Option<&str>,
  ) -> WakeOutcome {
    let rendered = resolve_error.to_string();
    if !rendered.starts_with("Unknown active session:") {
      return WakeOutcome::Failed(rendered);
    }
    let cwd = source
      .and_then(|(_, summary)| summary.get("cwd"))
      .and_then(Value::as_str)
      .map(str::to_string)
      .or_else(|| {
        std::env::current_dir()
          .ok()
          .map(|dir| dir.to_string_lossy().to_string())
      })
      .unwrap_or_else(|| "/".to_string());
    let sessions_dir = match source {
      Some((resident, _)) => {
        let descriptor = resident.descriptor.lock().await;
        descriptor
          .session_dir
          .as_deref()
          .map(crate::paths::expand_tilde)
      }
      None => None,
    };
    let sessions_dir =
      match sessions_dir.unwrap_or_else(|| crate::paths::sessions_dir(&self.options.agent_dir)) {
        Ok(dir) => dir,
        Err(error) => return WakeOutcome::Failed(error.to_string()),
      };
    let archive_dir = crate::workspace::session_archive::archive_dir(&self.options.agent_dir);
    let info = match crate::workspace::session_catalog::resolve_saved_session(
      &sessions_dir,
      &archive_dir,
      selector,
      &cwd,
    ) {
      Ok(Some(info)) => info,
      Ok(None) => {
        return if let Some(outcome) = self.wake_ledger_child(selector, kin).await {
          outcome
        } else {
          WakeOutcome::Unknown
        }
      }
      Err(error) => return WakeOutcome::Failed(error.to_string()),
    };
    if let Some(Err(refusal)) = kin.map(|kin| kin.admit(Some(&info.path), selector, selector)) {
      return WakeOutcome::Failed(refusal);
    }
    let session_path = info.path.to_string_lossy().to_string();
    if self.headless_parents.hosts_file(&info.path) {
      return WakeOutcome::Failed(format!(
        "Session {selector} runs in a headless client, not in this daemon"
      ));
    }
    if let Some(resident) = self.registry.find_by_session_file(&session_path).await {
      return WakeOutcome::Woken(resident);
    }
    let mut config = json!({ "cwd": info.cwd, "rlmDepth": info.rlm_depth });
    if let Some(script) = script {
      config["script"] = json!(script);
    }
    let create = DaemonCommand::Create {
      id: None,
      session_path: Some(session_path.clone()),
      continue_recent: Some(false),
      no_session: None,
      name: None,
      config: Some(config),
      runtime_metadata: None,
      lifecycle: None,
      env: None,
      launch_env: None,
      rest: Map::default(),
    };
    self.launch_revival_wake(create, &session_path).await
  }

  pub(crate) async fn launch_revival_wake(
    self: &Arc<Self>,
    create: DaemonCommand,
    session_file: &str,
  ) -> WakeOutcome {
    let launch = tokio::spawn({
      let supervisor = Arc::clone(self);
      async move { supervisor.launch_worker(&create, None).await }
    });
    let launched = tokio::time::timeout(
      std::time::Duration::from_millis(crate::supervisor::ROUTE_TIMEOUT_MS),
      launch,
    )
    .await;
    match launched {
      Ok(Ok(Ok((resident, create_summary)))) => {
        self
          .write_roster_summary_for_resident(&resident, &create_summary)
          .await;
        WakeOutcome::Woken(resident)
      }
      Ok(Ok(Err(error))) => {
        if let Some(resident) = self.registry.find_by_session_file(session_file).await {
          return WakeOutcome::Woken(resident);
        }
        WakeOutcome::Failed(format!("{error:#}"))
      }
      Ok(Err(join_error)) => WakeOutcome::Failed(format!("the revival launch task: {join_error}")),
      Err(_budget) => {
        if let Some(resident) = self.registry.find_by_session_file(session_file).await {
          return WakeOutcome::Woken(resident);
        }
        WakeOutcome::Failed(
          "the revival launch exceeded the route budget; retry the command".to_string(),
        )
      }
    }
  }
}

impl Supervisor {
  async fn wake_ledger_child(
    self: &Arc<Self>,
    selector: &str,
    kin: Option<&crate::transport::kin_gate::KinView>,
  ) -> Option<WakeOutcome> {
    let ledger = match self.rlm_spawn_ledger_for(None).await {
      Ok(ledger) => ledger,
      Err(error) => return Some(WakeOutcome::Failed(error.to_string())),
    };
    let edges = match ledger.live_edges() {
      Ok(edges) => edges,
      Err(error) => return Some(WakeOutcome::Failed(error.to_string())),
    };
    let mut matches: Vec<&crate::rlm_ledger::RlmLedgerEdge> = edges
      .iter()
      .filter(|edge| ledger_edge_matches(edge, selector))
      .collect();
    if let Some(kin) = kin {
      let mut refusal = None;
      matches.retain(|edge| {
        match kin.admit(Some(std::path::Path::new(&edge.child)), selector, selector) {
          Ok(()) => true,
          Err(refused) => {
            refusal.get_or_insert(refused);
            false
          }
        }
      });
      if let (true, Some(refusal)) = (matches.is_empty(), refusal) {
        return Some(WakeOutcome::Failed(refusal));
      }
    }
    match matches.len() {
      0 => None,
      1 => {
        let edge = matches.pop().expect("one match");
        let session_file = edge.child.clone();
        let depth = crate::session_store::read_session_info(std::path::Path::new(&session_file))
          .map_or(edge.depth, |info| info.rlm_depth);
        Some(
          self
            .launch_ledger_child_wake(&session_file, &edge.child_id, depth)
            .await,
        )
      }
      _ => Some(WakeOutcome::Failed(format!(
        "Ambiguous session selector \"{selector}\""
      ))),
    }
  }

  async fn launch_ledger_child_wake(
    self: &Arc<Self>,
    session_file: &str,
    child_id: &str,
    depth: u32,
  ) -> WakeOutcome {
    if let Some(resident) = self.registry.find_by_session_file(session_file).await {
      return WakeOutcome::Woken(resident);
    }
    let create = DaemonCommand::Create {
      id: None,
      session_path: Some(session_file.to_string()),
      continue_recent: Some(false),
      no_session: None,
      name: None,
      config: Some(json!({ "rlmDepth": depth })),
      runtime_metadata: Some(json!({ "kind": "subagent", "rlmChildId": child_id })),
      lifecycle: None,
      env: None,
      launch_env: None,
      rest: Map::default(),
    };
    self.launch_revival_wake(create, session_file).await
  }
}

fn ledger_edge_matches(edge: &crate::rlm_ledger::RlmLedgerEdge, selector: &str) -> bool {
  edge.name == selector
    || edge.child_id == selector
    || std::path::Path::new(&edge.child)
      .file_stem()
      .is_some_and(|stem| stem == selector)
}

fn sender_endpoint_from_summary(summary: &Value, client_id: &str) -> Value {
  let mut sender = json!({
      "activeSessionId": summary
          .get("activeSessionId")
          .or_else(|| summary.get("id"))
          .cloned()
          .unwrap_or(Value::Null),
      "sessionId": summary.get("sessionId").cloned().unwrap_or(Value::Null),
      "runtimeKind": summary
          .get("runtimeKind")
          .cloned()
          .unwrap_or_else(|| json!("top-level")),
      "clientId": client_id,
  });
  if let Some(name) = summary
    .get("sessionName")
    .and_then(Value::as_str)
    .filter(|name| !name.is_empty())
  {
    sender["sessionName"] = json!(name);
  }
  for field in [
    "parentActiveSessionId",
    "parentSessionId",
    "parentSessionPath",
  ] {
    if let Some(value) = summary
      .get(field)
      .and_then(Value::as_str)
      .filter(|value| !value.is_empty())
    {
      sender[field] = json!(value);
    }
  }
  sender
}

pub(crate) enum WakeOutcome {
  Woken(Arc<ResidentWorker>),
  Unknown,
  Failed(String),
}

#[cfg(test)]
mod tests;
