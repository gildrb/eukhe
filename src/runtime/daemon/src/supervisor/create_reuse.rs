use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use anyhow::{anyhow, bail, Result};
use eukhe_types::daemon::{DaemonCommand, DaemonSessionLifecycle};
use serde_json::{json, Value};

use crate::supervisor::registry::{canonical_session_file_string, ResidentWorker};
use crate::supervisor::{Supervisor, ROUTE_TIMEOUT_MS, WORKER_NOT_CONNECTED};
use crate::transport::backpressure::RouteAdmission;

const SETTLED_WAIT_ROUNDS: usize = 2;

const STOP_SETTLE_WAIT: Duration = Duration::from_secs(10);
const STOP_SETTLE_POLL: Duration = Duration::from_millis(50);
const OPENING_LOCK_WAIT: Duration = Duration::from_mins(2);

enum ReuseAnswer {
  Summary(Value),
  HolderGone,
}

fn checked_summary(session_path: &str, data: Value) -> Result<ReuseAnswer> {
  let Some(actual) = data["sessionFile"].as_str().filter(|path| !path.is_empty()) else {
    bail!("Session \"{session_path}\" worker no longer has a saved session");
  };
  if actual != session_path
    && canonical_session_file_string(actual) != canonical_session_file_string(session_path)
  {
    bail!("Session \"{session_path}\" worker changed sessions before reuse");
  }
  Ok(ReuseAnswer::Summary(data))
}

pub(crate) struct OpeningGuard<'a> {
  supervisor: &'a Supervisor,
  key: String,
  guard: Option<tokio::sync::OwnedMutexGuard<()>>,
}

impl Drop for OpeningGuard<'_> {
  fn drop(&mut self) {
    self.guard.take();
    self.supervisor.retire_opening_entry(&self.key);
  }
}

#[derive(Default)]
struct ReuseCandidates {
  ready: Option<Arc<ResidentWorker>>,
  waitable: Option<Arc<ResidentWorker>>,
  stopping: Option<Arc<ResidentWorker>>,
}

fn canonical_opening_key(path: &Path) -> String {
  crate::lease::canonical_session_path(path)
    .to_string_lossy()
    .to_string()
}

async fn resident_process_alive(resident: &Arc<ResidentWorker>) -> bool {
  let (pid, start_id) = {
    let descriptor = resident.descriptor.lock().await;
    (descriptor.pid, descriptor.process_start_id.clone())
  };
  if !crate::lease::is_process_alive(pid as u32).unwrap_or(true) {
    return false;
  }
  if let Some(expected) = start_id.as_deref() {
    if let Some(current) = crate::lease::get_process_start_id(pid as u32) {
      current == expected
    } else {
      true
    }
  } else {
    true
  }
}

fn create_target_file(command: &DaemonCommand) -> Result<Option<PathBuf>> {
  let DaemonCommand::Create {
    session_path,
    no_session,
    ..
  } = command
  else {
    return Ok(None);
  };
  if *no_session == Some(true) {
    return Ok(None);
  }
  let Some(raw_path) = session_path.as_deref() else {
    return Ok(None);
  };
  let path = crate::paths::expand_tilde(raw_path)?;
  if !crate::worker::durable_host::session_exists(&path)? {
    return Ok(None);
  }
  Ok(Some(crate::worker::durable_host::storage_for_path(&path).1))
}

impl Supervisor {
  pub(crate) async fn opening_guard(
    &self,
    command: &DaemonCommand,
  ) -> Result<Option<OpeningGuard<'_>>> {
    let Some(path) = create_target_file(command)? else {
      return Ok(None);
    };
    let key = canonical_opening_key(&path);
    let lock = {
      let mut map = self
        .opening_files
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
      map
        .entry(key.clone())
        .or_insert_with(|| Arc::new(tokio::sync::Mutex::new(())))
        .clone()
    };
    let Ok(guard) = tokio::time::timeout(OPENING_LOCK_WAIT, lock.lock_owned()).await else {
      return Err(::core::convert::Into::into(anyhow!(
        "Session \"{}\" worker is starting",
        path.to_string_lossy()
      )));
    };
    Ok(Some(OpeningGuard {
      supervisor: self,
      key,
      guard: Some(guard),
    }))
  }

  fn retire_opening_entry(&self, key: &str) {
    let mut map = self
      .opening_files
      .lock()
      .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(entry) = map.get(key) {
      if Arc::strong_count(entry) == 1 {
        map.remove(key);
      }
    }
  }

  pub(crate) async fn reuse_live_worker_for_create(
    self: &Arc<Self>,
    command: &DaemonCommand,
    client_id: &str,
  ) -> Result<Option<Value>> {
    let DaemonCommand::Create {
      lifecycle, config, ..
    } = command
    else {
      return Ok(None);
    };
    let budget = config
      .as_ref()
      .and_then(|config| config.get("budget"))
      .filter(|limits| !limits.is_null());
    let Some(path) = create_target_file(command)? else {
      return Ok(None);
    };
    let path_text = path.to_string_lossy().to_string();
    Supervisor::wait_for_adoption_signal(&mut self.boot_adoption.subscribe()).await;

    let mut settled_waits = 0;
    loop {
      let residents = self.registry.list_by_session_file(&path_text).await;
      let mut candidates = ReuseCandidates::default();
      for resident in residents {
        let state = resident.route_state();
        if self.is_stopping(&resident) || state.is_retired() {
          candidates.stopping.get_or_insert(resident);
        } else if state.is_ready() {
          candidates.ready.get_or_insert(resident);
        } else {
          candidates.waitable.get_or_insert(resident);
        }
      }

      for class in [&candidates.ready, &candidates.waitable] {
        let Some(resident) = class else {
          continue;
        };
        if let Some(rejection) =
          client_owned_conflict(resident, *lifecycle, client_id, &path_text).await
        {
          return Err(anyhow!(rejection));
        }
        match self.reuse_summary_or_holder(resident, &path_text).await? {
          ReuseAnswer::Summary(summary) => {
            if let Some(limits) = budget {
              let set = self
                .route_command_ready_typed(
                  resident,
                  "set_budget",
                  json!({ "limits": limits, "standing": true }),
                  ROUTE_TIMEOUT_MS,
                  RouteAdmission::Control,
                )
                .await?;
              if !set.success {
                let kept = self
                  .route_command_ready_typed(
                    resident,
                    "get_budget",
                    json!({}),
                    ROUTE_TIMEOUT_MS,
                    RouteAdmission::Control,
                  )
                  .await?;
                if kept.data.is_none_or(|data| data["budget"].is_null()) {
                  bail!(
                    "Session \"{path_text}\" budget was not set: {}",
                    set.error.unwrap_or_default()
                  );
                }
              }
            }
            return Ok(Some(summary));
          }
          ReuseAnswer::HolderGone => {
            settled_waits += 1;
            if settled_waits > SETTLED_WAIT_ROUNDS {
              bail!(
                "Session \"{path_text}\" worker is {}",
                self.effective_reuse_state(resident).await
              );
            }
            self.await_holder_gone(resident, &path_text).await?;
          }
        }
      }

      let Some(holder) = candidates.stopping.clone() else {
        return Ok(None);
      };
      settled_waits += 1;
      if settled_waits > SETTLED_WAIT_ROUNDS {
        bail!(
          "Session \"{path_text}\" worker is {}",
          self.effective_reuse_state(&holder).await
        );
      }
      self.await_holder_gone(&holder, &path_text).await?;
    }
  }

  async fn reuse_summary_or_holder(
    self: &Arc<Self>,
    resident: &Arc<ResidentWorker>,
    session_path: &str,
  ) -> Result<ReuseAnswer> {
    match self
      .route_command_ready_typed(
        resident,
        "get_state",
        json!({}),
        ROUTE_TIMEOUT_MS,
        RouteAdmission::Control,
      )
      .await
    {
      Ok(response) => {
        let data = response.data.filter(serde_json::Value::is_object);
        if let (true, Some(data)) = (response.success, data) {
          checked_summary(session_path, data)
        } else {
          Err(anyhow!(
            "Session \"{session_path}\" worker is unavailable for reuse: \
                       assigned root session is missing"
          ))
        }
      }
      Err(error) if error.to_string() == WORKER_NOT_CONNECTED => Ok(ReuseAnswer::HolderGone),
      Err(_) => {
        let state = self.effective_reuse_state(resident).await;
        let detail = {
          let last_error = resident.descriptor.lock().await.last_error.clone();
          last_error.map_or_default(|error| format!(": {error}"))
        };
        Err(anyhow!(
          "Session \"{session_path}\" worker is {state}{detail}"
        ))
      }
    }
  }

  async fn await_holder_gone(
    self: &Arc<Self>,
    resident: &Arc<ResidentWorker>,
    session_path: &str,
  ) -> Result<()> {
    let deadline = tokio::time::Instant::now() + STOP_SETTLE_WAIT;
    loop {
      if !resident_process_alive(resident).await {
        return Ok(());
      }
      if tokio::time::Instant::now() >= deadline {
        bail!(
          "Session \"{session_path}\" worker is {}",
          self.effective_reuse_state(resident).await
        );
      }
      tokio::time::sleep(STOP_SETTLE_POLL).await;
    }
  }

  async fn effective_reuse_state(&self, resident: &Arc<ResidentWorker>) -> &'static str {
    let route = if resident.cmd_tx.lock().await.is_some() {
      resident.route_state()
    } else {
      crate::supervisor::registry::RoutePhase::Disconnected
    };
    let lifecycle = resident.descriptor.lock().await.lifecycle;
    crate::transport::peer_tickets::effective_worker_state(
      route,
      lifecycle,
      self.is_stopping(resident),
    )
  }
}

async fn client_owned_conflict(
  resident: &Arc<ResidentWorker>,
  lifecycle: Option<DaemonSessionLifecycle>,
  client_id: &str,
  session_path: &str,
) -> Option<String> {
  if lifecycle != Some(DaemonSessionLifecycle::ClientOwned) {
    return None;
  }
  let (owner, live_id) = {
    let descriptor = resident.descriptor.lock().await;
    (
      descriptor.owner_client_id.clone(),
      descriptor.root_active_session_id.clone(),
    )
  };
  match owner.as_deref() {
    Some(owner) if owner != client_id => Some(format!(
      "Session is already active in {live_id}: {session_path}"
    )),
    _ => None,
  }
}

#[cfg(test)]
mod tests;
