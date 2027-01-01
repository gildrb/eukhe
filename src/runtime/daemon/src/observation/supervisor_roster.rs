use serde_json::Map;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, PoisonError};

use eukhe_types::daemon::agent_roster::AgentRosterEntry;
use eukhe_types::daemon::DaemonOutbound;
use serde_json::{json, Value};

use crate::observation::supervisor_roster_seed::family_descends_from;
use crate::protocol::{response_failure, response_success, DaemonResponse};
use crate::supervisor::registry::ResidentWorker;
use crate::supervisor::{ClientRouting, Supervisor, ROUTE_TIMEOUT_MS};
use crate::transport::backpressure::RouteAdmission;

pub(crate) struct PublishedRosterRow {
  pub(crate) value: Value,
  pub(crate) revision: Option<u64>,
}

pub(crate) struct WorkerRosterDelta {
  pub worker_token: String,
  pub summary: Value,
  pub removed: Vec<String>,
  pub sequence: Option<u64>,
  pub worker_instance_id: Option<String>,
}

impl Supervisor {
  pub(crate) async fn handle_roster_subscribe(
    self: &Arc<Self>,
    command_id: &str,
    type_name: &str,
  ) -> DaemonResponse {
    let pending = std::mem::take(
      &mut *self
        .pending_registration_seeds
        .lock()
        .unwrap_or_else(PoisonError::into_inner),
    );
    for handle in pending {
      let _ = handle.await;
    }
    let roster = self
      .roster
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .entries();
    response_success(
      Some(command_id),
      type_name,
      Some(json!({ "roster": roster })),
    )
  }

  pub(crate) async fn roster_seed_roots(self: &Arc<Self>) -> HashSet<PathBuf> {
    let mut roots = HashSet::new();
    for resident in self.registry.list().await {
      let descriptor = resident.descriptor.lock().await;
      let root = descriptor
        .session_file
        .as_deref()
        .or(descriptor.create_command.session_path.as_deref());
      if let Some(root) = root {
        roots.insert(crate::observation::rlm_roster::session_family_key(
          Path::new(root),
        ));
      }
    }
    roots
  }

  pub(crate) fn handle_roster_unsubscribe(command_id: &str, type_name: &str) -> DaemonResponse {
    response_success(Some(command_id), type_name, None)
  }

  pub(crate) async fn handle_worker_roster_delta(
    self: &Arc<Self>,
    command_id: &str,
    type_name: &str,
    delta: WorkerRosterDelta,
  ) -> DaemonResponse {
    let WorkerRosterDelta {
      worker_token,
      summary,
      removed,
      sequence,
      worker_instance_id,
    } = delta;
    let Some(resident) = self.registry.find_by_token(&worker_token).await else {
      return response_failure(
        Some(command_id),
        type_name,
        "Worker authentication failed",
        None,
      );
    };
    let (entry, removed_ids) = {
      let mut descriptor = resident.descriptor.lock().await;
      let (entry, removed_ids) = {
        let mut roster = self.roster.lock().unwrap_or_else(PoisonError::into_inner);
        if !roster.accept_delta_sequence(
          &resident.worker_id,
          worker_instance_id.as_deref().unwrap_or(""),
          sequence.unwrap_or(0),
        ) {
          return response_success(Some(command_id), type_name, None);
        }
        let written = roster.write_summary(summary, Some(&resident.worker_id), None);
        let entry = roster
          .mark_heard(
            &written.agent_id,
            crate::util::iso_from_unix_ms(crate::util::now_ms()),
          )
          .unwrap_or(written);
        let mut removed_ids = roster.retire_swapped_roots(&resident.worker_id, &entry);
        for agent_id in removed {
          if roster.get(&agent_id).is_some() {
            roster.delete(&agent_id);
            removed_ids.push(agent_id);
          }
        }
        (entry, removed_ids)
      };
      self.follow_roster_identity(&resident, &mut descriptor);
      (entry, removed_ids)
    };
    self.push_roster_update(vec![entry], removed_ids);
    response_success(Some(command_id), type_name, None)
  }

  fn follow_roster_identity(
    &self,
    resident: &Arc<ResidentWorker>,
    descriptor: &mut tokio::sync::MutexGuard<'_, eukhe_types::daemon::DaemonWorkerDescriptor>,
  ) {
    if self.sync_root_identity_from_roster(resident, descriptor) {
      resident.clear_identity_quarantine();
    }
  }

  #[cfg(test)]
  pub(crate) fn write_roster_summary(
    &self,
    summary: &Value,
    worker_id: Option<&str>,
  ) -> Option<AgentRosterEntry> {
    let entry = self
      .roster
      .lock()
      .unwrap()
      .write_summary(summary.clone(), worker_id, None);
    self.push_roster_update(vec![entry.clone()], Vec::new());
    Some(entry)
  }

  pub(crate) async fn write_roster_summary_for_resident(
    self: &Arc<Self>,
    resident: &Arc<ResidentWorker>,
    summary: &Value,
  ) -> Option<AgentRosterEntry> {
    let stamped_instance = summary
      .get("workerInstanceId")
      .and_then(serde_json::Value::as_str)
      .filter(|stamped| !stamped.is_empty());
    let instance = if let Some(stamped) = stamped_instance {
      stamped.to_string()
    } else {
      resident
        .descriptor
        .lock()
        .await
        .worker_instance_id
        .clone()
        .unwrap_or_default()
    };
    let counter = summary
      .get("rosterDeltaSequence")
      .and_then(serde_json::Value::as_u64);
    let (entry, swapped) = {
      let mut descriptor = resident.descriptor.lock().await;
      let (entry, swapped) = {
        let mut roster = self.roster.lock().unwrap_or_else(PoisonError::into_inner);
        if !roster.accept_roster_pull(&resident.worker_id, &instance, counter) {
          return None;
        }
        let entry = roster.write_summary(summary.clone(), Some(&resident.worker_id), None);
        let swapped = roster.retire_swapped_roots(&resident.worker_id, &entry);
        (entry, swapped)
      };
      self.follow_roster_identity(resident, &mut descriptor);
      (entry, swapped)
    };
    self.push_roster_update(vec![entry.clone()], swapped);
    Some(entry)
  }

  pub(crate) async fn refresh_roster_entry(
    self: &Arc<Self>,
    resident: &Arc<ResidentWorker>,
  ) -> bool {
    let response = self
      .route_command_typed(
        resident,
        "get_state",
        json!({}),
        ROUTE_TIMEOUT_MS,
        RouteAdmission::Control,
      )
      .await;
    let Ok(DaemonResponse {
      success: true,
      data: Some(data),
      ..
    }) = response
    else {
      return false;
    };
    self
      .write_roster_summary_for_resident(resident, &data)
      .await
      .is_some()
  }

  pub(crate) async fn passivate_roster_worker(self: &Arc<Self>, worker_id: &str, ephemeral: bool) {
    let (owned, unowned_at_start) = {
      let mut roster = self.roster.lock().unwrap_or_else(PoisonError::into_inner);
      let (owned, unowned_at_start): (Vec<_>, Vec<_>) = roster
        .entries()
        .into_iter()
        .filter(|entry| entry.worker_id.as_deref().is_none_or(|id| id == worker_id))
        .partition(|entry| entry.worker_id.is_some());
      roster.forget_worker_sequences(worker_id);
      (owned, unowned_at_start)
    };
    let ledger_view = self.live_edges_and_parents().await;
    let empty_parents = HashMap::new();
    let parent_by_child = ledger_view
      .as_ref()
      .map_or(&empty_parents, |(_, parents)| parents);
    let roots = self.roster_seed_roots().await;
    let bucket_fold = self.deleted_descendant_usage_bucket().await;
    let replacement_live = self
      .registry
      .get(worker_id)
      .await
      .is_some_and(|resident| !resident.route_state().is_retired());
    if replacement_live {
      return;
    }
    let mut changed = Vec::new();
    let mut removed = Vec::new();
    {
      let mut roster = self.roster.lock().unwrap_or_else(PoisonError::into_inner);
      if let Some((ticket, bucket)) = bucket_fold {
        changed.extend(roster.set_deleted_descendant_usage(ticket, bucket));
      }
      let mut settle: Vec<AgentRosterEntry> = owned;
      for late in roster.entries_for_worker(worker_id) {
        if !settle
          .iter()
          .any(|entry: &AgentRosterEntry| entry.agent_id == late.agent_id)
        {
          settle.push(late.clone());
        }
      }
      let sweep = ledger_view
        .is_ok()
        .then_some(unowned_at_start)
        .into_iter()
        .flatten();
      for entry in settle.into_iter().chain(sweep) {
        if roster
          .get(&entry.agent_id)
          .is_none_or(|current| current.worker_id != entry.worker_id)
        {
          continue;
        }
        let subagent = entry
          .summary
          .get("rlmChildId")
          .and_then(Value::as_str)
          .is_some();
        let anchored = !subagent
          || entry
            .summary
            .get("sessionFile")
            .and_then(Value::as_str)
            .is_some_and(|file| {
              parent_by_child
                .get(&crate::observation::rlm_roster::session_family_key(
                  Path::new(file),
                ))
                .is_some_and(|parent| family_descends_from(parent_by_child, parent, &roots))
            });
        if anchored && entry.worker_id.is_none() {
          continue;
        }
        if anchored && !ephemeral && entry.queued_child != Some(true) {
          changed.push(roster.write_summary(passivated_summary(entry.summary), None, None));
        } else {
          roster.delete(&entry.agent_id);
          removed.push(entry.agent_id);
        }
      }
    }
    self.push_roster_update(changed, removed);
  }

  pub(crate) fn push_roster_update(&self, changed: Vec<AgentRosterEntry>, removed: Vec<String>) {
    let mut last = self
      .last_published_roster
      .lock()
      .unwrap_or_else(PoisonError::into_inner);
    let mut changed = changed;
    changed.retain(|entry| {
      let Some(published) = serde_json::to_value(entry).ok() else {
        return true;
      };
      let is_new = last.get(&entry.agent_id).map(|row| &row.value) != Some(&published);
      if is_new {
        last.insert(
          entry.agent_id.clone(),
          PublishedRosterRow {
            value: published,
            revision: None,
          },
        );
      }
      is_new
    });
    let mut removed = removed;
    removed.retain(|id| last.remove(id).is_some());
    if changed.is_empty() && removed.is_empty() {
      return;
    }
    self.broadcast_roster_update(&changed, removed);
  }

  pub(crate) fn push_roster_update_unguarded(
    &self,
    changed: &[AgentRosterEntry],
    removed: Vec<String>,
  ) {
    if changed.is_empty() && removed.is_empty() {
      return;
    }
    let mut last = self
      .last_published_roster
      .lock()
      .unwrap_or_else(PoisonError::into_inner);
    for entry in changed {
      if let Ok(published) = serde_json::to_value(entry) {
        last.insert(
          entry.agent_id.clone(),
          PublishedRosterRow {
            value: published,
            revision: None,
          },
        );
      }
    }
    for id in &removed {
      last.remove(id);
    }
    self.broadcast_roster_update(changed, removed);
  }

  fn broadcast_roster_update(&self, changed: &[AgentRosterEntry], removed: Vec<String>) {
    let update = DaemonOutbound::RosterUpdate {
      changed: serde_json::to_value(changed).unwrap_or(Value::Null),
      removed: (!removed.is_empty()).then_some(removed),
      resync: None,
      rest: Map::default(),
    };
    let Ok(payload) = serde_json::to_value(&update) else {
      return;
    };
    let _ = self.events.send((
      ClientRouting::RosterSubscribers,
      std::sync::Arc::new(payload),
    ));
  }
}

impl crate::observation::agent_roster::AgentRoster {
  fn retire_swapped_roots(&mut self, worker_id: &str, entry: &AgentRosterEntry) -> Vec<String> {
    let swapped = self.swapped_out_root_rows(worker_id, entry);
    for agent_id in &swapped {
      self.delete(agent_id);
    }
    swapped
  }
}

fn passivated_summary(summary: Value) -> Value {
  let mut summary = summary;
  let Some(object) = summary.as_object_mut() else {
    return summary;
  };
  let registrations = ["hasRegisteredHeartbeat", "hasRegisteredCronJob"]
    .map(|key| (key, object.get(key).and_then(Value::as_bool) == Some(true)));
  for key in [
    "activeSessionId",
    "directAttachedClients",
    "hasActiveHeartbeat",
    "hasRegisteredHeartbeat",
    "hasRegisteredCronJob",
    "hasRunningRlmChildren",
    "isBashRunning",
    "isRunningTools",
    "workerState",
    "workerPid",
  ] {
    object.remove(key);
  }
  object.insert("activity".to_string(), json!("idle"));
  object.insert("isSessionActive".to_string(), json!(false));
  object.insert("isStreaming".to_string(), json!(false));
  object.insert("isCompacting".to_string(), json!(false));
  object.insert("attachedClients".to_string(), json!(0));
  for (key, registered) in registrations {
    if registered {
      object.insert(key.to_string(), json!(true));
    }
  }
  if let Some(session_id) = object.get("sessionId").and_then(Value::as_str) {
    object.insert("id".to_string(), json!(session_id));
  }
  normalize_model_to_durable_pair(object);
  summary
}

fn normalize_model_to_durable_pair(object: &mut serde_json::Map<String, Value>) {
  let Some(model) = object.get("model") else {
    return;
  };
  let Some(provider) = model.get("provider").and_then(Value::as_str) else {
    return;
  };
  if model.get("modelId").and_then(Value::as_str).is_some() {
    return;
  }
  let Some(model_id) = model.get("id").and_then(Value::as_str) else {
    return;
  };
  object.insert(
    "model".to_string(),
    json!({ "provider": provider, "modelId": model_id }),
  );
}

#[cfg(test)]
use crate::observation::supervisor_roster_seed::tests::drain_roster_pushes;

#[cfg(test)]
mod delta_push;
#[cfg(test)]
mod passivation;
