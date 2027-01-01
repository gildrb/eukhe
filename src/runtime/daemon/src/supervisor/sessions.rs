use std::collections::HashMap;

use eukhe_core::storage::SessionLocation;
use futures::future::join_all;

use super::{
  anyhow, json, mpsc, paths, reservation_key, subscribers, Arc, DaemonCommand, DaemonResponse,
  DaemonSessionLifecycle, NameScope, NameUnavailable, Outbound, Path, PathBuf, ResidentWorker,
  Result, RouteAdmission, Supervisor, Value, ROUTE_TIMEOUT_MS, SUMMARY_TIMEOUT_MS,
};
use crate::workspace::session_scan::{
  list_sessions_in, scan_summaries, CatalogBudget, CatalogLimit, SessionCwd, TextCapture,
};

struct SavedScanCancellation(Arc<std::sync::atomic::AtomicBool>);

impl Drop for SavedScanCancellation {
  fn drop(&mut self) {
    self.0.store(true, std::sync::atomic::Ordering::Release);
  }
}

struct CreateNameReservation {
  supervisor: Arc<Supervisor>,
  key: String,
}

impl Drop for CreateNameReservation {
  fn drop(&mut self) {
    self
      .supervisor
      .pending_session_names
      .lock()
      .unwrap_or_else(std::sync::PoisonError::into_inner)
      .remove(&self.key);
  }
}

pub(super) fn list_response(
  command_id: &str,
  command: &str,
  rows: Result<Vec<Value>>,
) -> DaemonResponse {
  let data = rows.map(list_data).map(Some);
  crate::protocol::result_response(Some(command_id), command, data)
}

fn list_data(rows: Vec<Value>) -> Value {
  Value::Object(
    [("sessions".to_owned(), Value::Array(rows))]
      .into_iter()
      .collect(),
  )
}

/// # Errors
pub fn saved_root_session_list(dir: &Path) -> Result<Value> {
  let mut summaries = Vec::new();
  let mut budget = CatalogBudget::new();
  scan_summaries(dir, None, None, |_, _, info| {
    budget.charge(&info)?;
    summaries.push(saved_session_summary(&info));
    Ok(true)
  })?;
  Ok(list_data(summaries))
}

async fn run_scan<T: Send + 'static>(scan: impl FnOnce() -> T + Send + 'static) -> Result<T> {
  tokio::task::spawn_blocking(scan)
    .await
    .map_err(|error| anyhow!("the saved-session scan failed: {error}"))
}

impl Supervisor {
  pub(super) fn record_session_binding(
    &self,
    active_session_id: &str,
    session_id: Option<&str>,
    session_file: Option<&str>,
  ) {
    if let Some((previous_ids, binding)) =
      self
        .session_bindings
        .record(active_session_id, session_id, session_file)
    {
      for previous in previous_ids {
        self.log_line(&format!(
          "session binding superseded: {previous} -> {} (file {:?})",
          binding.active_session_id, binding.session_file
        ));
        let event = json!({
            "type": "session_binding",
            "previousActiveSessionId": previous,
            "activeSessionId": binding.active_session_id,
            "sessionId": binding.session_id,
            "sessionFile": binding.session_file,
        });
        self.publish_session_event(&previous, &event);
      }
    }
  }

  pub(crate) async fn rebind_connection(
    &self,
    selector: &str,
    resident: &Arc<ResidentWorker>,
    attached: &Arc<subscribers::ClientSubscriptions>,
  ) -> String {
    let current = resident.worker_id.clone();
    self.log_line(&format!(
      "rebinding stale session id {selector} -> {current}"
    ));
    attached.rebind_subscription(&self.editor_subscribers, selector, &current);
    let was_attached = attached.rebind(&self.session_subscribers, selector, &current);
    if was_attached {
      let (session_id, session_file) = {
        let descriptor = resident.descriptor.lock().await;
        (
          descriptor.root_session_id.clone(),
          descriptor.session_file.clone(),
        )
      };
      self.publish_session_event(
        &current,
        &json!({
            "type": "session_binding",
            "previousActiveSessionId": selector,
            "activeSessionId": current,
            "sessionId": session_id,
            "sessionFile": session_file,
        }),
      );
    }
    current
  }

  pub(crate) async fn binding_target(&self, selector: &str) -> Option<Arc<ResidentWorker>> {
    let binding = self.session_bindings.binding_for(selector)?;
    let binding_session_id = binding.session_id.as_deref()?.to_string();
    let session_file = binding.session_file.as_deref()?.to_string();
    let resident = self.registry.find_by_session_file(&session_file).await?;
    let resident_session = resident.descriptor.lock().await.root_session_id.clone();
    if resident_session.as_deref() != Some(binding_session_id.as_str()) {
      return None;
    }
    if resident.cmd_tx.lock().await.is_none() {
      return None;
    }
    if !resident.route_state().is_ready() {
      return None;
    }
    Some(resident)
  }

  fn list_directory(&self, session_dir: Option<&str>) -> Result<PathBuf> {
    if let Some(dir) = session_dir {
      paths::expand_tilde(dir)
    } else {
      paths::sessions_dir(&self.options.agent_dir)
    }
  }

  pub(super) async fn handle_saved_roots(
    &self,
    session_dir: Option<&str>,
    cwd: Option<&str>,
    id: Option<&str>,
  ) -> Result<Vec<Value>> {
    let dir = self.list_directory(session_dir)?;
    let cwd = cwd.map(str::to_owned);
    let id = id.map(str::to_owned);
    let cancellation = SavedScanCancellation(Arc::default());
    let cancelled = Arc::clone(&cancellation.0);
    run_scan(move || {
      let mut rows = Vec::new();
      let mut budget = CatalogBudget::new();
      scan_summaries(&dir, cwd.as_deref(), id.as_deref(), |_, _, mut info| {
        if cancelled.load(std::sync::atomic::Ordering::Acquire) {
          return Ok(false);
        }
        if info.rlm_depth != 0 || info.parent_session_path.is_some() {
          return Ok(true);
        }
        if id.is_some() {
          info.first_message = String::new();
          info.name = None;
        }
        budget.charge(&info)?;
        rows.push(json!({
          "path": info.path.to_string_lossy(),
          "id": info.id,
          "cwd": info.cwd,
          "modified": info.modified,
          "name": info.name,
          "firstMessage": info.first_message,
        }));
        Ok(id.is_none() || rows.len() < 2)
      })?;
      Ok(rows)
    })
    .await?
  }

  pub(super) async fn handle_saved_session_list(
    self: &Arc<Self>,
    cwd: Option<&str>,
    session_dir: Option<&str>,
    active_session_id: Option<&str>,
    scope: &Value,
    command_id: &str,
    stream: &tokio::sync::mpsc::Sender<(Vec<Outbound>, bool)>,
  ) -> Result<Vec<Value>> {
    let resident_dir;
    let current = scope.as_str() == Some("current");
    let scoped_cwd = |cwd: &str| current.then_some(cwd).map(str::to_owned);
    let (cwd, session_dir) = if let Some(id) = active_session_id {
      let Some(resident) = self.registry.get(id).await else {
        return Err(::core::convert::Into::into(anyhow!(
          "Unknown active session: {id}"
        )));
      };
      let descriptor = resident.descriptor.lock().await;
      let fields = &descriptor.create_command.rest;
      let cwd = fields.get("cwd").and_then(Value::as_str).unwrap_or("/");
      resident_dir = fields
        .get("sessionDir")
        .and_then(Value::as_str)
        .map(str::to_owned);
      (scoped_cwd(cwd), resident_dir.as_deref())
    } else {
      // Preserve the wire error for a cwd-addressed request without a cwd.
      let Some(cwd) = cwd else {
        return Err(::core::convert::Into::into({
          anyhow!("The \"paths[0]\" property must be of type string, got undefined")
        }));
      };
      (scoped_cwd(cwd), session_dir)
    };
    let dir = self.list_directory(session_dir)?;
    let cancellation = SavedScanCancellation(Arc::default());
    let scan_cancelled = Arc::clone(&cancellation.0);
    let stream_rows = stream.clone();
    let scan_command_id = command_id.to_string();
    let scan_active_session_id = active_session_id.map(str::to_owned);
    let (infos, file_total, cwd) = run_scan(move || -> Result<_> {
      let cwd = SessionCwd::new(cwd.as_deref());
      let (infos, file_total) = list_sessions_in(&dir, &cwd, |index, total, info| {
        if scan_cancelled.load(std::sync::atomic::Ordering::Acquire) {
          return false;
        }
        let item = session_list_item(
          &scan_command_id,
          saved_session_row(info),
          scan_active_session_id.as_deref(),
        );
        let progress = session_list_progress(
          &scan_command_id,
          index + 1,
          total,
          scan_active_session_id.as_deref(),
        );
        let bundle = (vec![Outbound::Line(item), Outbound::Line(progress)], false);
        match stream_rows.try_send(bundle) {
          Ok(()) => true,
          Err(mpsc::error::TrySendError::Closed(_)) => false,
          Err(mpsc::error::TrySendError::Full((mut unsent, stopped))) => {
            unsent.pop();
            !matches!(
              stream_rows.try_send((unsent, stopped)),
              Err(mpsc::error::TrySendError::Closed(_))
            )
          }
        }
      })?;
      Ok((infos, file_total, cwd))
    })
    .await??;
    if stream.is_closed() {
      return Err(anyhow!("the saved-session consumer disconnected"));
    }
    let mut resident_roots = Vec::new();
    for resident in self.registry.list().await {
      let descriptor = resident.descriptor.lock().await;
      if let Some(session_file) = &descriptor.session_file {
        resident_roots.push(crate::observation::rlm_roster::RosterWalkRoot {
          session_file: PathBuf::from(session_file),
          active_session_id: Some(descriptor.root_active_session_id.clone()),
        });
      }
    }
    let ledger = self.rlm_spawn_ledger_for(session_dir).await?;
    let merge_ledger = Arc::clone(&ledger);
    let merge_stream = stream.clone();
    let merge_cancelled = Arc::clone(&cancellation.0);
    let merge_supervisor = Arc::clone(self);
    let saved_count = infos.len();
    let mut infos = run_scan(move || -> Result<_> {
      let keep_reading =
        || !merge_cancelled.load(std::sync::atomic::Ordering::Acquire) && !merge_stream.is_closed();
      if !keep_reading() {
        return Err(anyhow!("the saved-session consumer disconnected"));
      }
      let mut infos = infos;
      let mut budget = CatalogBudget::new();
      let mut roots = Vec::with_capacity(infos.len() + resident_roots.len());
      for info in &infos {
        budget.charge(info)?;
        roots.push(crate::observation::rlm_roster::RosterWalkRoot {
          session_file: info.path.clone(),
          active_session_id: None,
        });
      }
      roots.extend(resident_roots);
      let passive = crate::observation::rlm_roster::walk_passive_rlm_children_with(
        &merge_ledger,
        &roots,
        budget,
        keep_reading,
        merge_supervisor.passive_reader(TextCapture::Search),
      );
      if !keep_reading() {
        return Err(anyhow!("the saved-session consumer disconnected"));
      }
      match passive {
        Err(error)
          if error.is::<CatalogLimit>()
            || error.is::<eukhe_core::storage::history::discovery::SessionSelectorError>() =>
        {
          return Err(error)
        }
        Err(error) => {
          // A broken ledger still degrades to the saved rows.
          merge_supervisor.log_line(&format!(
            "Could not merge passive RLM descendants: {error:#}"
          ));
        }
        Ok(passive) => {
          infos.extend(
            passive
              .into_iter()
              .map(crate::observation::rlm_roster::passive_child_info)
              .filter(|info| cwd.matches(&info.cwd)),
          );
        }
      }
      Ok(infos)
    })
    .await??;
    for info in &infos[saved_count..] {
      let item = session_list_item(command_id, saved_session_row(info), active_session_id);
      stream
        .send((vec![Outbound::Line(item)], false))
        .await
        .map_err(|_| anyhow!("the saved-session consumer disconnected"))?;
    }
    let usage_stream = stream.clone();
    let usage_cancelled = Arc::clone(&cancellation.0);
    let supervisor = Arc::clone(self);
    infos = run_scan(move || -> Result<_> {
      let keep_reading =
        || !usage_cancelled.load(std::sync::atomic::Ordering::Acquire) && !usage_stream.is_closed();
      if !keep_reading() {
        return Err(anyhow!("the saved-session consumer disconnected"));
      }
      match ledger.deleted_descendant_usage_by_parent_with(keep_reading) {
        Ok(bucket) => {
          let bucket = crate::observation::rlm_roster::bucket_by_family(bucket);
          for info in &mut infos {
            if !keep_reading() {
              return Err(anyhow!("the saved-session consumer disconnected"));
            }
            let path = crate::observation::rlm_roster::session_family_key(&info.path);
            info.deleted_descendant_usage = bucket.get(path.to_string_lossy().as_ref()).cloned();
          }
        }
        Err(error) if error.is::<CatalogLimit>() => return Err(error),
        Err(error) => supervisor.log_line(&format!(
          "Could not attach deleted-descendant usage: {error:#}"
        )),
      }
      if !keep_reading() {
        return Err(anyhow!("the saved-session consumer disconnected"));
      }
      Ok(infos)
    })
    .await??;
    if file_total > 0 {
      let completion = session_list_progress(command_id, file_total, file_total, active_session_id);
      let _ = stream.send((vec![Outbound::Line(completion)], false)).await;
    }
    Ok(
      infos
        .into_iter()
        .map(|info| saved_session_row(&info))
        .collect(),
    )
  }

  fn passive_reader(
    &self,
    capture: TextCapture,
  ) -> impl FnMut(&Path) -> Option<crate::session_store::SessionInfo> + '_ {
    let runtime = std::cell::OnceCell::new();
    move |path| {
      #[cfg(test)]
      tests::before_passive_read(path);
      match SessionLocation::from_path(path.to_owned()).saved().ok()?? {
        SessionLocation::Durable(dir) => {
          let reader = runtime.get_or_init(|| {
            tokio::runtime::Builder::new_current_thread()
              .enable_all()
              .build()
              .inspect_err(|error| {
                self.log_line(&format!(
                  "Could not start a session storage reader: {error}"
                ));
              })
          });
          capture.read_durable(reader.as_ref().ok()?, &dir)
        }
        SessionLocation::Legacy(file) => {
          let mut reader = std::fs::File::open(&file).ok()?;
          crate::session_store::read_session_info_from(&mut reader, &file, capture)
            .inspect_err(|error| eprintln!("eukhe-daemon: {error}"))
            .ok()
            .flatten()
        }
      }
    }
  }

  pub(super) async fn handle_list(
    self: &Arc<Self>,
    all: Option<bool>,
    cwd: Option<&str>,
    session_dir: Option<&str>,
  ) -> Result<Vec<Value>> {
    let dir = self.list_directory(session_dir)?;
    if all != Some(true) {
      let residents = self.registry.list().await;
      return Ok(self.worker_summaries(&residents).await);
    }
    let cwd = cwd.map(str::to_owned);
    let mut residents = Vec::new();
    let mut resident_roots = Vec::new();
    for resident in self.registry.list().await {
      let descriptor = resident.descriptor.lock().await;
      if let Some(session_file) = &descriptor.session_file {
        let identity = (
          session_file.clone(),
          descriptor.root_active_session_id.clone(),
        );
        drop(descriptor);
        residents.push(resident);
        resident_roots.push(identity);
      }
    }
    let summaries_by_resident = self.worker_summaries(&residents).await;
    let ledger = self.rlm_spawn_ledger_for(session_dir).await?;
    let supervisor = Arc::clone(self);
    run_scan(move || -> Result<Vec<Value>> {
      let mut resident_by_file = ResidentRoots::new(&dir, resident_roots.len());
      for ((session_file, active_session_id), summary) in
        resident_roots.into_iter().zip(summaries_by_resident)
      {
        resident_by_file.push(ResidentRoot {
          session_file: crate::lease::canonical_session_path(Path::new(&session_file)),
          summary,
          active_session_id,
        });
      }
      let mut summaries = Vec::new();
      let mut roots = Vec::new();
      let mut budget = CatalogBudget::new();
      scan_summaries(&dir, cwd.as_deref(), None, |_, _, info| {
        budget.charge(&info)?;
        let (active_session_id, summary) = match resident_by_file.take(&info.path) {
          Some(root) => (Some(root.active_session_id), root.summary),
          None => (None, saved_session_summary(&info)),
        };
        roots.push(crate::observation::rlm_roster::RosterWalkRoot {
          session_file: info.path,
          active_session_id,
        });
        summaries.push(summary);
        Ok(true)
      })?;
      let mut resident_only = Vec::with_capacity(resident_by_file.roots.len());
      for root in resident_by_file.roots {
        roots.push(crate::observation::rlm_roster::RosterWalkRoot {
          session_file: root.session_file,
          active_session_id: Some(root.active_session_id),
        });
        resident_only.push(root.summary);
      }
      let children = crate::observation::rlm_roster::walk_passive_rlm_children_with(
        &ledger,
        &roots,
        budget,
        || true,
        supervisor.passive_reader(TextCapture::Summary),
      )
      .map_err(|error| anyhow!("Could not walk passive RLM children: {error:#}"))?;
      summaries.extend(
        children
          .iter()
          .map(crate::observation::rlm_roster::passive_child_summary),
      );
      summaries.append(&mut resident_only);
      Ok(summaries)
    })
    .await?
    .inspect_err(|error| self.log_line(&error.to_string()))
  }

  async fn worker_summary(self: &Arc<Self>, resident: &Arc<ResidentWorker>) -> Value {
    let response = self
      .route_command_typed(
        resident,
        "get_state",
        json!({}),
        SUMMARY_TIMEOUT_MS,
        RouteAdmission::Control,
      )
      .await;
    match response {
      Ok(response) if response.success => response
        .data
        .unwrap_or_else(|| offline_summary(&resident.worker_id)),
      _ => offline_summary(&resident.worker_id),
    }
  }

  async fn worker_summaries(self: &Arc<Self>, residents: &[Arc<ResidentWorker>]) -> Vec<Value> {
    join_all(
      residents
        .iter()
        .map(|resident| self.worker_summary(resident)),
    )
    .await
  }

  pub(crate) async fn handle_create(
    self: &Arc<Self>,
    command: &DaemonCommand,
    client_id: String,
  ) -> Result<Value> {
    let opening_guard = self.opening_guard(command).await?;
    if let Some(summary) = self
      .reuse_live_worker_for_create(command, &client_id)
      .await?
    {
      return Ok(summary);
    }
    // TS `createRlmSubagentRuntime` (#2396): the sibling name is held
    // under a daemon-wide reservation for the whole fresh-launch
    // admission and re-asserted at this boundary, so a same-name
    // sibling that lands mid-admission fails closed before the durable
    // ledger edge is appended. TS reserves names only on the subagent
    // admission path (a named open of a live session reuses it above,
    // and a root create keeps the plain live check), so only a
    // `kind: "subagent"` create reserves.
    // The binding owns the reservation guard: it releases the key
    // only when `handle_create` returns (the RAII drop), holding the
    // name across the whole launch and durable admission.
    let name_scope = if let DaemonCommand::Create {
      name: Some(name),
      runtime_metadata,
      ..
    } = command
    {
      Some(create_name_scope(name, runtime_metadata.as_ref()))
    } else {
      None
    };
    let _name_reservation = self.reserve_subagent_create_name(command, name_scope.as_ref())?;
    if let Some(scope) = &name_scope {
      self.assert_session_name_available(scope).await?;
    }
    let owner_client_id = matches!(
      command,
      DaemonCommand::Create {
        lifecycle: Some(DaemonSessionLifecycle::ClientOwned),
        ..
      }
    )
    .then_some(client_id);
    let (resident, create_summary) = self.launch_worker(command, owner_client_id).await?;
    if let Err(error) = self
      .record_rlm_child_admission(command, &create_summary)
      .await
    {
      let _ = self.stop_worker(&resident).await;
      return Err(error);
    }
    drop(opening_guard);
    let summary = match self
      .route_command_typed(
        &resident,
        "get_state",
        json!({}),
        ROUTE_TIMEOUT_MS,
        RouteAdmission::Control,
      )
      .await
    {
      Ok(response) if response.success => response.data.unwrap_or_else(|| create_summary.clone()),
      _ => create_summary.clone(),
    };
    self
      .write_roster_summary_for_resident(&resident, &summary)
      .await;
    if let Some(root) = summary
      .get("sessionFile")
      .and_then(Value::as_str)
      .or_else(|| create_summary.get("sessionFile").and_then(Value::as_str))
    {
      let seeded = self.seed_roster_family_edges(Path::new(&root)).await;
      if !seeded.is_empty() {
        self.spawn_seeded_hydration(seeded);
      }
    }
    Ok(summary)
  }

  async fn assert_session_name_available(self: &Arc<Self>, scope: &NameScope) -> Result<()> {
    if scope.name.trim().is_empty() {
      return Err(anyhow!("Session name cannot be empty"));
    }
    for summary in self.worker_summaries(&self.registry.list().await).await {
      let session_name = summary.get("sessionName").and_then(Value::as_str);
      let depth = summary
        .get("rlmDepth")
        .and_then(Value::as_u64)
        .and_then(|depth| u32::try_from(depth).ok())
        .unwrap_or(0);
      let parent = summary.get("parentSessionPath").and_then(Value::as_str);
      let id = summary
        .get("sessionId")
        .and_then(Value::as_str)
        .unwrap_or_default();
      if scope.conflicts(id, session_name, depth, parent) {
        return Err(anyhow!(
          "Agent name \"{}\" is unavailable: an agent of that name already exists at depth {} under this parent",
          scope.name,
          scope.depth
        ));
      }
    }
    Ok(())
  }

  fn reserve_subagent_create_name(
    self: &Arc<Self>,
    command: &DaemonCommand,
    scope: Option<&NameScope>,
  ) -> Result<Option<CreateNameReservation>> {
    let DaemonCommand::Create {
      name: Some(_),
      runtime_metadata: Some(metadata),
      ..
    } = command
    else {
      return Ok(None);
    };
    if metadata.get("kind").and_then(Value::as_str) != Some("subagent") {
      return Ok(None);
    }
    let Some(scope) = scope else {
      return Ok(None);
    };
    let key = reservation_key(scope);
    let reserved = self
      .pending_session_names
      .lock()
      .unwrap_or_else(std::sync::PoisonError::into_inner)
      .insert(key.clone());
    if !reserved {
      return Err(
        NameUnavailable {
          name: scope.name.clone(),
          depth: scope.depth,
        }
        .into(),
      );
    }
    Ok(Some(CreateNameReservation {
      supervisor: Arc::clone(self),
      key,
    }))
  }
}

fn create_name_scope(name: &str, runtime_metadata: Option<&Value>) -> NameScope {
  let metadata = runtime_metadata
    .filter(|metadata| metadata.get("kind").and_then(Value::as_str) == Some("subagent"));
  let Some(metadata) = metadata else {
    return NameScope {
      id: String::new(),
      name: name.to_owned(),
      depth: 0,
      parent_session_id: None,
      parent_session_path: None,
    };
  };
  NameScope {
    id: String::new(),
    name: name.to_owned(),
    depth: u32::try_from(
      metadata
        .get("rlmDepth")
        .and_then(Value::as_u64)
        .unwrap_or(1),
    )
    .unwrap_or(1),
    parent_session_id: metadata
      .get("parentSessionId")
      .and_then(Value::as_str)
      .map(str::to_string),
    parent_session_path: metadata
      .get("parentSessionFile")
      .and_then(Value::as_str)
      .map(str::to_string),
  }
}

struct ResidentRoot {
  session_file: PathBuf,
  summary: Value,
  active_session_id: String,
}

impl ResidentRoot {
  fn name_in(&self, directory: &Path) -> Option<&std::ffi::OsStr> {
    self
      .session_file
      .file_name()
      .filter(|_| self.session_file.parent() == Some(directory))
  }
}

struct ResidentRoots {
  roots: Vec<ResidentRoot>,
  directory: PathBuf,
  by_name: HashMap<std::ffi::OsString, usize>,
}

impl ResidentRoots {
  fn new(dir: &Path, capacity: usize) -> Self {
    Self {
      roots: Vec::with_capacity(capacity),
      directory: crate::lease::canonical_session_path(dir),
      by_name: HashMap::with_capacity(capacity),
    }
  }

  fn push(&mut self, root: ResidentRoot) {
    if let Some(name) = root.name_in(&self.directory) {
      self
        .by_name
        .entry(name.to_owned())
        .or_insert(self.roots.len());
    }
    self.roots.push(root);
  }

  fn take(&mut self, path: &Path) -> Option<ResidentRoot> {
    let index = self.by_name.remove(path.file_name()?)?;
    let root = self.roots.swap_remove(index);
    if let Some(at) = self
      .roots
      .get(index)
      .and_then(|moved| moved.name_in(&self.directory))
      .and_then(|name| self.by_name.get_mut(name))
    {
      *at = (*at).min(index);
    }
    Some(root)
  }
}

#[test]
fn resident_merge_matches_first_remaining_root_after_swaps() {
  let mut roots = ResidentRoots::new(Path::new("/"), 4);
  for (id, path) in [
    ("a", "/a"),
    ("b", "/b"),
    ("other", "/other/b"),
    ("alias", "/b"),
  ] {
    roots.push(ResidentRoot {
      session_file: PathBuf::from(path),
      active_session_id: id.to_string(),
      summary: json!(id),
    });
  }
  assert_eq!(
    roots.take(Path::new("/a")).map(|root| root.summary),
    Some(json!("a"))
  );
  assert_eq!(
    roots.take(Path::new("/b")).map(|root| root.summary),
    Some(json!("alias"))
  );
  assert_eq!(
    roots
      .roots
      .into_iter()
      .map(|root| root.summary)
      .collect::<Vec<_>>(),
    [json!("other"), json!("b")]
  );
}

pub(super) fn saved_session_summary(info: &crate::session_store::SessionInfo) -> Value {
  let mut row = json!({
      "id": info.id,
      "lifecycle": crate::observation::rlm_roster::inactive_lifecycle(info),
      "activity": "idle",
      "isSessionActive": false,
      "activeSessionId": info.id,
      "sessionId": info.id,
      "sessionFile": info.path.to_string_lossy(),
      "sessionName": info.name,
      "cwd": info.cwd,
      "isStreaming": false,
      "isCompacting": false,
      "attachedClients": 0,
      "messageCount": info.message_count,
      "sessionActions": { "queuedCount": 0, "steering": [], "followUps": [] },
      "created": info.created,
      "modified": info.modified,
      "firstMessage": info.first_message,
      "rlmDepth": info.rlm_depth,
  });
  insert_optional(
    &mut row,
    "parentSessionPath",
    info
      .parent_session_path
      .as_ref()
      .map(|parent| json!(parent)),
  );
  insert_optional(
    &mut row,
    "thinkingLevel",
    info.thinking_level.as_ref().map(|level| json!(level)),
  );
  insert_optional(
    &mut row,
    "usage",
    info.usage.as_ref().map(|usage| json!(usage)),
  );
  row
}

fn insert_optional(object: &mut Value, key: &str, value: Option<Value>) {
  if let Some(value) = value {
    object[key] = value;
  }
}

fn offline_summary(worker_id: &str) -> Value {
  json!({
      "id": worker_id,
      "lifecycle": "recovering",
      "activity": "idle",
      "isSessionActive": false,
      "sessionId": "",
      "cwd": "",
      "isStreaming": false,
      "isCompacting": false,
      "attachedClients": 0,
      "messageCount": 0,
      "sessionActions": { "queuedCount": 0, "steering": [], "followUps": [] },
  })
}

fn session_list_item(command_id: &str, session: Value, active_session_id: Option<&str>) -> Value {
  let mut item = json!({
      "id": command_id,
      "type": "session_list_item",
      "command": "list_saved_sessions",
  });
  item["session"] = session;
  insert_optional(
    &mut item,
    "activeSessionId",
    active_session_id.map(Value::from),
  );
  item
}

fn session_list_progress(
  command_id: &str,
  loaded: usize,
  total: usize,
  active_session_id: Option<&str>,
) -> Value {
  let mut progress = json!({
      "id": command_id,
      "type": "session_list_progress",
      "command": "list_saved_sessions",
      "loaded": loaded,
      "total": total,
  });
  insert_optional(
    &mut progress,
    "activeSessionId",
    active_session_id.map(Value::from),
  );
  progress
}

pub(super) fn saved_session_row(info: &crate::session_store::SessionInfo) -> Value {
  let mut row = json!({
      "path": info.path.to_string_lossy(),
      "id": info.id,
      "cwd": info.cwd,
      "rlmDepth": info.rlm_depth,
      "created": info.created,
      "modified": info.modified,
      "messageCount": info.message_count,
      "firstMessage": info.first_message,
      "allMessagesText": info.all_messages_text,
      "state": info.state.as_ref().map(|state| json!({ "status": state })),
  });
  insert_optional(&mut row, "name", info.name.as_ref().map(|name| json!(name)));
  insert_optional(
    &mut row,
    "parentSessionPath",
    info
      .parent_session_path
      .as_ref()
      .map(|parent| json!(parent)),
  );
  insert_optional(
    &mut row,
    "model",
    info
      .model
      .as_ref()
      .map(|(provider, model_id)| json!({ "provider": provider, "modelId": model_id })),
  );
  insert_optional(
    &mut row,
    "usage",
    info.usage.as_ref().map(|usage| json!(usage)),
  );
  insert_optional(
    &mut row,
    "deletedDescendantUsage",
    info
      .deleted_descendant_usage
      .as_ref()
      .map(|deleted| json!(deleted)),
  );
  insert_optional(
    &mut row,
    "thinkingLevel",
    info.thinking_level.as_ref().map(|level| json!(level)),
  );
  row
}

#[cfg(test)]
#[path = "sessions_tests.rs"]
mod tests;
