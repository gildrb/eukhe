use crate::cron::JobSource;
use std::future::Future;
use std::pin::Pin;

use serde_json::{json, Value};

use crate::cron::store::{
  AgentCronJobStore, CreateAgentCronJobInput, RlmHeartbeatStatusUpdate, RlmHeartbeatUpdate,
};
use crate::cron::{AgentCronJob, DEFAULT_HEARTBEAT_DELIVERY_MODE};

#[derive(Clone)]
pub struct KernelCronWiring {
  pub store: std::sync::Arc<crate::cron::store::AgentCronJobStore>,
  pub binding: Option<KernelCronBinding>,
  pub mutation_hook: Option<RlmHeartbeatMutationHook>,
}

#[derive(Clone, Debug)]
pub struct KernelCronBinding {
  pub active_session_id: String,
  pub session_id: String,
  pub session_file: String,
  pub cwd: String,
}

impl std::fmt::Debug for KernelCronWiring {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    f.debug_struct("KernelCronWiring")
      .field("binding", &self.binding)
      .finish_non_exhaustive()
  }
}

#[must_use]
pub fn rlm_heartbeat_host_response(job: &AgentCronJob) -> Value {
  json!({
      "id": job.id,
      "status": job.status,
      "label": job.label,
      "delivery_mode": job.delivery_mode.unwrap_or(DEFAULT_HEARTBEAT_DELIVERY_MODE),
      "instruction": job.prompt,
      "schedule": serde_json::to_value(&job.schedule).unwrap_or(Value::Null),
      "created_at": job.created_at,
      "updated_at": job.updated_at,
      "next_run_at": job.next_run_at,
      "last_run_at": job.last_run_at,
      "last_error": job.last_error,
      "run_count": job.run_count,
  })
}

#[derive(Debug, Clone)]
pub struct RlmHeartbeatMutation {
  pub job: AgentCronJob,
  pub drop_queued: bool,
}

pub type RlmHeartbeatMutationHook = std::sync::Arc<
  dyn Fn(RlmHeartbeatMutation) -> Pin<Box<dyn Future<Output = ()> + Send>> + Send + Sync,
>;

#[derive(Debug)]
pub struct RlmHeartbeatHostOutcome {
  pub response: Value,
  pub mutation: Option<RlmHeartbeatMutation>,
}

impl RlmHeartbeatHostOutcome {
  fn changed(heartbeat: Option<AgentCronJob>, drop_queued: bool) -> Self {
    Self {
      response: json!({ "heartbeat": heartbeat.as_ref().map(rlm_heartbeat_host_response) }),
      mutation: heartbeat.map(|job| RlmHeartbeatMutation { job, drop_queued }),
    }
  }
}

/// # Errors
pub fn handle_rlm_heartbeat_host_request(
  request_type: &str,
  payload: &Value,
  store: &AgentCronJobStore,
  active_session_id: &str,
  binding: &SessionBinding,
) -> anyhow::Result<RlmHeartbeatHostOutcome> {
  let empty = serde_json::Map::new();
  let record = payload.as_object().unwrap_or(&empty);
  let required = |name: &str| {
    record
      .get(name)
      .and_then(Value::as_str)
      .ok_or_else(|| anyhow::anyhow!("{request_type} {name} must be a string"))
  };
  let provided = |name: &str| record.get(name).filter(|value| !value.is_null());
  let string_field = |name: &str| {
    provided(name)
      .map(|value| {
        value.as_str().map(str::to_owned).ok_or_else(|| {
          anyhow::anyhow!("rlm_heartbeat.{request_type} {name} must be a string when provided")
        })
      })
      .transpose()
  };
  let delivery_mode = provided("delivery_mode").map(|value| {
        value.as_str().and_then(super::delivery_mode).ok_or_else(|| anyhow::anyhow!(
            "rlm_heartbeat.{request_type} delivery_mode must be \"steer\" or \"follow_up\" when provided"
        ))
    }).transpose()?;
  let now = super::store::now_millis();
  match request_type {
    "rlm_heartbeat.list" => {
      let include_inactive = matches!(record.get("include_inactive"), Some(Value::Bool(true)));
      let heartbeats = store.list_rlm_heartbeats(active_session_id, include_inactive);
      Ok(RlmHeartbeatHostOutcome {
        response: json!({
            "heartbeats": heartbeats
                .iter()
                .map(rlm_heartbeat_host_response)
                .collect::<Vec<_>>(),
        }),
        mutation: None,
      })
    }
    "rlm_heartbeat.create" => {
      let instruction = required("instruction")?;
      let interval = string_field("interval")?;
      let label = string_field("label")?;
      let create_input = CreateAgentCronJobInput {
        active_session_id: active_session_id.to_string(),
        session_id: binding.session_id.clone(),
        session_file: binding.session_file.clone(),
        cwd: binding.cwd.clone(),
        source: Some(JobSource::RlmHeartbeat),
        now: Some(now),
        prompt: instruction.to_string(),
        label,
        schedule_text: interval.unwrap_or_else(|| "every 5m".to_string()),
        delivery_mode,
        ..Default::default()
      };
      let heartbeat = store.create_rlm_heartbeat(&create_input)?;
      Ok(RlmHeartbeatHostOutcome::changed(
        Some(heartbeat),
        /*drop_queued*/ false,
      ))
    }
    "rlm_heartbeat.update" => {
      let id = required("id")?;
      let instruction = string_field("instruction")?;
      let interval = string_field("interval")?;
      let label = string_field("label")?;
      let status = provided("status")
        .map(|value| match value.as_str() {
          Some("pause") => Ok(RlmHeartbeatStatusUpdate::Pause),
          Some("resume") => Ok(RlmHeartbeatStatusUpdate::Resume),
          _ => anyhow::bail!(
            "rlm_heartbeat.update status must be \"pause\" or \"resume\" when provided"
          ),
        })
        .transpose()?;
      if instruction.is_none()
        && interval.is_none()
        && label.is_none()
        && status.is_none()
        && delivery_mode.is_none()
      {
        anyhow::bail!("rlm_heartbeat.update requires at least one field to update");
      }
      let drop_queued = instruction.is_some()
        || interval.is_some()
        || status == Some(RlmHeartbeatStatusUpdate::Pause)
        || delivery_mode.is_some();
      let heartbeat = store.update_rlm_heartbeat(
        active_session_id,
        id,
        &RlmHeartbeatUpdate {
          label,
          prompt: instruction,
          schedule_text: interval,
          status,
          delivery_mode,
          now: Some(now),
        },
      )?;
      Ok(RlmHeartbeatHostOutcome::changed(heartbeat, drop_queued))
    }
    "rlm_heartbeat.delete" => {
      let id = required("id")?;
      let heartbeat = store.delete_rlm_heartbeat(active_session_id, id, now)?;
      Ok(RlmHeartbeatHostOutcome::changed(
        heartbeat, /*drop_queued*/ true,
      ))
    }
    _ => anyhow::bail!("unknown RLM heartbeat request type \"{request_type}\""),
  }
}

pub struct SessionBinding {
  pub session_id: String,
  pub session_file: String,
  pub cwd: String,
}

#[cfg(test)]
mod tests {
  use super::*;

  fn binding() -> SessionBinding {
    SessionBinding {
      session_id: "session-1".to_string(),
      session_file: "/w/session.jsonl".to_string(),
      cwd: "/w".to_string(),
    }
  }

  fn heartbeat_store() -> AgentCronJobStore {
    let dir = tempfile::TempDir::new().unwrap();
    AgentCronJobStore::new(dir.path().join("jobs.json"))
  }

  #[test]
  fn rlm_heartbeat_host_requests() {
    let store = heartbeat_store();
    let bind = binding();
    let created = handle_rlm_heartbeat_host_request(
      "rlm_heartbeat.create",
      &json!({ "instruction": "watch pods", "interval": "every 10m", "label": "podwatch" }),
      &store,
      "live-1",
      &bind,
    )
    .unwrap();
    let heartbeat = created.response.get("heartbeat").cloned().unwrap();
    assert_eq!(heartbeat["status"], "active");
    assert_eq!(heartbeat["instruction"], "watch pods");
    assert_eq!(heartbeat["label"], "podwatch");
    assert_eq!(heartbeat["delivery_mode"], "steer");
    assert!(heartbeat["schedule"]["kind"].is_string());
    let mutation = created.mutation.expect("create mutation");
    assert_eq!(mutation.job.id, heartbeat["id"].as_str().unwrap());
    assert_eq!(mutation.job.source, JobSource::RlmHeartbeat);
    assert_eq!(mutation.job.active_session_id, "live-1");
    assert!(!mutation.drop_queued);
    let id = heartbeat["id"].as_str().unwrap();
    let listed = handle_rlm_heartbeat_host_request(
      "rlm_heartbeat.list",
      &json!({ "include_inactive": true }),
      &store,
      "live-1",
      &bind,
    )
    .unwrap();
    assert_eq!(listed.response["heartbeats"].as_array().unwrap().len(), 1);
    assert!(listed.mutation.is_none(), "a catalog read mutates nothing");
    let paused = handle_rlm_heartbeat_host_request(
      "rlm_heartbeat.update",
      &json!({ "id": id, "status": "pause" }),
      &store,
      "live-1",
      &bind,
    )
    .unwrap();
    assert_eq!(paused.response["heartbeat"]["status"], "paused");
    let mutation = paused.mutation.expect("pause mutation");
    assert!(mutation.drop_queued);
    let error = handle_rlm_heartbeat_host_request(
      "rlm_heartbeat.update",
      &json!({ "id": id }),
      &store,
      "live-1",
      &bind,
    )
    .unwrap_err();
    assert!(error.to_string().contains("at least one field"));
    let resumed = handle_rlm_heartbeat_host_request(
      "rlm_heartbeat.update",
      &json!({ "id": id, "status": "resume" }),
      &store,
      "live-1",
      &bind,
    )
    .unwrap();
    assert_eq!(resumed.response["heartbeat"]["status"], "active");
    assert!(!resumed.mutation.expect("resume mutation").drop_queued);
    let deleted = handle_rlm_heartbeat_host_request(
      "rlm_heartbeat.delete",
      &json!({ "id": id }),
      &store,
      "live-1",
      &bind,
    )
    .unwrap();
    assert_eq!(deleted.response["heartbeat"]["status"], "cancelled");
    assert!(deleted.mutation.expect("delete mutation").drop_queued);
    let again = handle_rlm_heartbeat_host_request(
      "rlm_heartbeat.delete",
      &json!({ "id": id }),
      &store,
      "live-1",
      &bind,
    )
    .unwrap();
    assert_eq!(again.response["heartbeat"]["status"], "cancelled");
    let error =
      handle_rlm_heartbeat_host_request("rlm_heartbeat.nope", &json!({}), &store, "live-1", &bind)
        .unwrap_err();
    assert!(error
      .to_string()
      .contains("unknown RLM heartbeat request type"));
  }
}
