//! The saved-session surfaces: the `list`/`list_saved_sessions`/`create`
//! handlers, the stale-id binding and rebind seam, and the saved-row
//! builders.
use futures::future::join_all;

use super::{
  anyhow, json, mpsc, paths, reservation_key, subscribers, Arc, DaemonCommand, DaemonResponse,
  DaemonSessionLifecycle, NameScope, NameUnavailable, Outbound, Path, PathBuf, ResidentWorker,
  Result, RouteAdmission, Supervisor, Value, ROUTE_TIMEOUT_MS, SUMMARY_TIMEOUT_MS,
};
use crate::session_scan::list_sessions_with;

/// Dropping the request also stops work already running on the blocking pool.
struct SavedScanCancellation(Arc<std::sync::atomic::AtomicBool>);

impl Drop for SavedScanCancellation {
  fn drop(&mut self) {
    self.0.store(true, std::sync::atomic::Ordering::Release);
  }
}

/// One spawn-name reservation held across a fresh-launch create (TS
/// `createRlmSubagentRuntime`'s `pendingSessionNames` hold, #2396): the
/// reservation is the only cross-create serializer for a same-name
/// admission (the per-file single-flight below cannot see a different
/// session file), and the guard releases the key when the create ends,
/// whatever its outcome.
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
  let data = rows.map(|rows| {
    Some(Value::Object(
      [("sessions".to_owned(), Value::Array(rows))]
        .into_iter()
        .collect(),
    ))
  });
  crate::protocol::result_response(Some(command_id), command, data)
}

async fn run_scan<T: Send + 'static>(scan: impl FnOnce() -> T + Send + 'static) -> Result<T> {
  tokio::task::spawn_blocking(scan)
    .await
    .map_err(|error| anyhow!("the saved-session scan failed: {error}"))
}

impl Supervisor {
  /// Record one session binding (the stale-id rebind table). A supersede
  /// (a new worker taking over a session file another id was bound to)
  /// notifies the clients still attached to the superseded id through the
  /// `session_binding` event, so they re-attach to the session's current
  /// id and keep receiving its events.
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

  /// Retarget one connection at a session's current resident after its
  /// selector was superseded (the stale-active-id rebind seam shared by
  /// the generic route and the admission route). The connection keeps
  /// exactly its prior attached-ness under the current id, and a
  /// previously-attached client is told where it now points through a
  /// `session_binding` frame routed to the id it now holds - the
  /// supersede-time notice raced the attach roster, so this one cannot
  /// be dropped. A Detach never reaches the rebind: the seam answers it
  /// supervisor-side (the stale worker is gone, and the replacement's
  /// attach must not be dropped). Returns the current id the routed
  /// frame must carry.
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

  /// The current resident a superseded selector rebinds to (the
  /// stale-id rebind seam): the binding table maps the selector to its
  /// session's durable identity, the registry's live roster holds the
  /// resident that identity currently belongs to. `None` keeps the
  /// unknown-selector failure - only a binding whose session has a live
  /// resident rebinds.
  pub(crate) async fn binding_target(&self, selector: &str) -> Option<Arc<ResidentWorker>> {
    let binding = self.session_bindings.binding_for(selector)?;
    // A binding without a session id identifies no durable session:
    // its create never completed, and whatever later owns the file
    // path is a different session (or none at all) - rebinding into
    // it is the foreign-session hazard, not a recovery.
    let binding_session_id = binding.session_id.as_deref()?.to_string();
    let session_file = binding.session_file.as_deref()?.to_string();
    let resident = self.registry.find_by_session_file(&session_file).await?;
    // The resident must BE the binding's session, not merely hold its
    // file: a reused path must not let one session's stale ids
    // rebind into the different session that now owns the path - the
    // durable id is the identity the rebind follows.
    let resident_session = resident.descriptor.lock().await.root_session_id.clone();
    if resident_session.as_deref() != Some(binding_session_id.as_str()) {
      return None;
    }
    // Only a connected resident rebinds: a worker mid-teardown or one
    // left by a failed launch would answer `Session worker is not
    // connected` instead of the unknown-session failure the client can
    // act on.
    if resident.cmd_tx.lock().await.is_none() {
      return None;
    }
    // Only a session-ready resident rebinds: a replacement's command
    // channel exists before its create replay finishes, so a command
    // routed mid-replay would bounce off the worker's require-created
    // gate instead of waiting out the replacement. `None` keeps the
    // unknown-session failure - the client's own retry (the TUI
    // re-attaches by the durable session id) rides the
    // replacement-aware route and lands once the replay answers.
    if !resident.route_state().session_ready {
      return None;
    }
    Some(resident)
  }

  fn list_directory(&self, session_dir: Option<&str>) -> Result<PathBuf> {
    match session_dir {
      Some(dir) => paths::expand_tilde(dir),
      None => paths::sessions_dir(&self.options.agent_dir),
    }
  }

  /// Stream `session_list_item`/`session_list_progress` before the authoritative rows.
  pub(super) async fn handle_saved_session_list(
    self: &Arc<Self>,
    cwd: Option<&str>,
    session_dir: Option<&str>,
    active_session_id: Option<&str>,
    scope: &Value,
    command_id: &str,
    stream: &tokio::sync::mpsc::Sender<(Vec<Outbound>, bool)>,
  ) -> Result<Vec<Value>> {
    // Session-addressed form: use the live worker's cwd and session dir.
    let resident_dir;
    let current = scope.as_str() == Some("current");
    let scoped_cwd = |cwd: &str| current.then_some(cwd).map(str::to_owned);
    let (cwd, session_dir) = if let Some(id) = active_session_id {
      let resident = self
        .registry
        .get(id)
        .await
        .ok_or_else(|| anyhow!("Unknown active session: {id}"))?;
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
      let cwd = cwd.ok_or_else(|| {
        anyhow!("The \"paths[0]\" property must be of type string, got undefined")
      })?;
      (scoped_cwd(cwd), session_dir)
    };
    let dir = self.list_directory(session_dir)?;
    let cancellation = SavedScanCancellation(Arc::default());
    let scan_cancelled = Arc::clone(&cancellation.0);
    // The catalog streams WHILE the scan runs (TS
    // `listSessionsFromDir`'s per-file `onSession`/`onProgress`: the
    // client's rows appear through the scan instead of after it). The
    // frames ride the SAME per-connection channel the final response
    // later travels, so the stream stays strictly ordered ahead of its
    // own response; the fold runs on the blocking pool, so a grown
    // store never head-of-lines a runtime worker (the #2723 class).
    let stream_rows = stream.clone();
    let scan_command_id = command_id.to_string();
    let scan_active_session_id = active_session_id.map(str::to_owned);
    let (infos, file_total, cwd) = run_scan(move || {
      let (infos, file_total) = list_sessions_with(&dir, cwd.as_deref(), |index, total, info| {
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
        // A failed send is the connection loop's death notice (its
        // receiver is gone): the remaining folds serve nobody, so
        // the callback stops the scan (the response travels the
        // same dead channel and drops with it). The scan runs on
        // the blocking pool, so it must never wait on client I/O:
        // a FULL queue skips the PROGRESS frame first and retries
        // the row (the row is the data; the frame is a UI hint),
        // and a still-full queue skips the row too — the terminal
        // response carries the authoritative rows regardless,
        // and the fold still has to visit every file for the data
        // itself.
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
      });
      (infos, file_total, cwd)
    })
    .await?;
    // The saved catalog scan never visits session-artifacts, where RLM
    // children persist: merge the passive ledger walk so a passivated
    // descendant stays catalog-visible (TS
    // `withPassiveRlmDescendantInfos`; a broken ledger degrades to the
    // saved rows alone, it never fails the catalog).
    if stream.is_closed() {
      return Err(anyhow!("the saved-session consumer disconnected"));
    }
    let mut resident_roots = Vec::new();
    for resident in self.registry.list().await {
      let descriptor = resident.descriptor.lock().await;
      if let Some(session_file) = &descriptor.session_file {
        resident_roots.push(crate::rlm_roster::RosterWalkRoot {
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
      let mut roots: Vec<_> = infos
        .iter()
        .map(|info| crate::rlm_roster::RosterWalkRoot {
          session_file: info.path.clone(),
          active_session_id: None,
        })
        .collect();
      roots.extend(resident_roots);
      // Reuse one storage-reader runtime across the family rather than
      // creating and joining a helper thread for every durable child.
      let runtime = std::cell::OnceCell::new();
      let passive = crate::rlm_roster::walk_passive_rlm_children_with(
        &merge_ledger,
        &roots,
        keep_reading,
        |path| {
          #[cfg(test)]
          tests::before_passive_read(path);
          if let Some(dir) = crate::session_store::durable_storage_of(path) {
            match runtime.get_or_init(|| {
              tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .inspect_err(|error| {
                  merge_supervisor.log_line(&format!(
                    "Could not start a session storage reader: {error}"
                  ));
                })
            }) {
              Ok(runtime) => runtime.block_on(crate::session_store::read_durable_session_info(
                &dir,
                &eukhe_chord::context::BACKGROUND_CONTEXT,
              )),
              Err(_) => None,
            }
          } else {
            crate::session_store::read_session_info(path)
          }
        },
      );
      if !keep_reading() {
        return Err(anyhow!("the saved-session consumer disconnected"));
      }
      match passive {
        Ok(passive) => infos.extend(
          passive
            .into_iter()
            .map(crate::rlm_roster::passive_child_info)
            .filter(|info| cwd.as_deref().is_none_or(|cwd| info.cwd == cwd)),
        ),
        Err(error) => {
          // A broken ledger still degrades to the saved rows.
          merge_supervisor.log_line(&format!(
            "Could not merge passive RLM descendants: {error:#}"
          ));
        }
      }
      Ok(infos)
    })
    .await??;
    // The passive ledger children stream too: items only; the saved
    // phase above owns progress. No filesystem work remains in this loop.
    for info in &infos[saved_count..] {
      let item = session_list_item(command_id, saved_session_row(info), active_session_id);
      stream
        .send((vec![Outbound::Line(item)], false))
        .await
        .map_err(|_| anyhow!("the saved-session consumer disconnected"))?;
    }
    // Every row - scanned or passive-merged - carries its tombstoned
    // descendants' spend (TS `withPassiveRlmDescendantInfos`'s
    // deleted-usage half): one bucket read per list, attached by
    // canonical parent path so the agents-view recursive rollup bills
    // deleted subagents to the parent that spent them. A broken ledger
    // degrades to bare rows, exactly like the passive merge above.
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
          let bucket = crate::rlm_roster::bucket_by_family(bucket);
          for info in &mut infos {
            if !keep_reading() {
              return Err(anyhow!("the saved-session consumer disconnected"));
            }
            let path = crate::rlm_roster::session_family_key(&info.path);
            info.deleted_descendant_usage = bucket.get(path.to_string_lossy().as_ref()).cloned();
          }
        }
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
    // The scan's completion marker: the per-file progress counts
    // DIRECTORY entries, while the rows only stream for valid files,
    // so the last per-row progress can land short of the total when
    // an invalid file yields no row (TS's onProgress counts every
    // file, valid or not, so its stream always reaches its total).
    // One final frame names the scan's end exactly; a consumer
    // waiting for `loaded == total` observes completion.
    if file_total > 0 {
      let completion = session_list_progress(command_id, file_total, file_total, active_session_id);
      let _ = stream.send((vec![Outbound::Line(completion)], false)).await;
    }
    // The streamed rows already reached the client through the scan
    // (and the passive merge above); the terminal response is the
    // authoritative array (the scan never re-orders after streaming).
    Ok(infos.iter().map(saved_session_row).collect())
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
    // TS `buildSessionList` order: saved rows (resident ones
    // replaced in place by their live summary), then passive
    // ledger children, then resident-only rows. The residents'
    // summaries run concurrently (each bounded by
    // `SUMMARY_TIMEOUT_MS`) and the filesystem walk runs in the
    // blocking pool, so one wedged worker cannot stall the list.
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
        // Resident roots carry their active session id
        // so passive children of a resident parent
        // report parentActiveSessionId.
        resident_roots.push(identity);
      }
    }
    let summaries_by_resident = self.worker_summaries(&residents).await;
    let ledger = self.rlm_spawn_ledger_for(session_dir).await?;
    run_scan(move || -> Result<Vec<Value>> {
      let (infos, _) = list_sessions_with(&dir, cwd.as_deref(), |_, _, _| true);
      let mut resident_by_file = Vec::with_capacity(resident_roots.len());
      for ((session_file, active_session_id), summary) in
        resident_roots.into_iter().zip(summaries_by_resident)
      {
        resident_by_file.push(ResidentRoot {
          session_file: crate::lease::canonical_session_path(Path::new(&session_file)),
          summary,
          active_session_id,
        });
      }
      let mut summaries = Vec::with_capacity(infos.len());
      let mut roots = Vec::with_capacity(infos.len() + resident_by_file.len());
      for info in &infos {
        let canonical = crate::lease::canonical_session_path(&info.path);
        let (active_session_id, summary) = match resident_by_file
          .iter()
          .position(|root| root.session_file == canonical)
        {
          Some(at) => {
            let root = resident_by_file.swap_remove(at);
            (Some(root.active_session_id), root.summary)
          }
          None => (None, saved_session_summary(info)),
        };
        roots.push(crate::rlm_roster::RosterWalkRoot {
          session_file: info.path.clone(),
          active_session_id,
        });
        summaries.push(summary);
      }
      let mut resident_only = Vec::with_capacity(resident_by_file.len());
      for root in resident_by_file {
        roots.push(crate::rlm_roster::RosterWalkRoot {
          session_file: root.session_file,
          active_session_id: Some(root.active_session_id),
        });
        resident_only.push(root.summary);
      }
      let children = crate::rlm_roster::walk_passive_rlm_children(&ledger, &roots)
        .map_err(|error| anyhow!("Could not walk passive RLM children: {error:#}"))?;
      summaries.extend(
        children
          .iter()
          .map(crate::rlm_roster::passive_child_summary),
      );
      summaries.append(&mut resident_only);
      Ok(summaries)
    })
    .await?
    .inspect_err(|error| self.log_line(&error.to_string()))
  }

  /// One resident's live summary (`get_state`), with the recovering-row
  /// fallback for an unreachable worker.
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
    // The per-file open single-flight (TS `openingWorkers`): one
    // create at a time per session file. A concurrent open waits
    // behind this one and then reuses the worker it launched — both
    // reaching the launch would race the runtime session lease.
    let opening_guard = self.opening_guard(command).await?;
    // TS `createOrReuseWorker`'s reuse seam: an open of a session file
    // a live worker already serves answers the LIVE binding (the
    // client attaches next) instead of launching a second worker over
    // the same file — a launch the runtime session lease would reject
    // with `Session is already active`. `None` keeps the launch path.
    // The seam runs BEFORE the name check (TS reserves names only on
    // the fresh-launch path): a named open of an already-active
    // session reuses it — its own name is not a conflict.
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
    let name_scope = match command {
      DaemonCommand::Create {
        name: Some(name),
        runtime_metadata,
        ..
      } => Some(create_name_scope(name, runtime_metadata.as_ref())),
      _ => None,
    };
    let _name_reservation = self.reserve_subagent_create_name(command, name_scope.as_ref())?;
    if let Some(scope) = &name_scope {
      self.assert_session_name_available(scope).await?;
    }
    // TS daemon-supervisor.ts: only a `client_owned`-lifecycle create
    // is client-owned (`ownerClientId = command.lifecycle ===
    // "client_owned" ? clientId : undefined`); unspecified and
    // `Resident` lifecycles are unowned. Every RLM child spawn
    // declares `Resident`, so a spawned child never inherits the
    // spawning client's ownership: passivation deletes an owned
    // worker's rows, and a stopped child under a surviving root must
    // passivate instead (the walk e2e asserts the passive row
    // survives the kill). A `None`-lifecycle create being owner-
    // marked would hide its live session from every other client
    // (`assertWorkerAccessibleToClient`), so it stays unowned too.
    let owner_client_id = matches!(
      command,
      DaemonCommand::Create {
        lifecycle: Some(DaemonSessionLifecycle::ClientOwned),
        ..
      }
    )
    .then_some(client_id);
    let (resident, create_summary) = self.launch_worker(command, owner_client_id).await?;
    // The launch registered its worker (the registry insert precedes
    // the spawn). The single-flight stays held through the spawn
    // admission below: an admission failure tears the resident down,
    // and a concurrent open that had just reused it would hold a
    // summary for a worker that no longer exists.
    // Spawn admission is the moment the supervisor knows the child's
    // edge firsthand. The ledger is the only topology store, so the
    // append's outcome is load-bearing: admission fails if the spawn
    // record cannot be made durable (a swallowed failure would admit a
    // child that listing and hydration can never find after
    // passivation). Admission reads the CREATE response: it is
    // authoritative (launch_worker rejects a sessioned create without
    // a durable non-empty session file). A fresh get_state here races
    // worker replacement (a rebooting worker mid-replay answers
    // without the session file yet) and would tear down a healthy
    // child on a stale miss.
    if let Err(error) = self
      .record_rlm_child_admission(command, &create_summary)
      .await
    {
      // Never leave an admitted-but-unrecorded child running: the
      // ledger is the only topology store.
      let _ = self.stop_worker(&resident).await;
      return Err(error);
    }
    // The admission settled: the single-flight may release (a
    // concurrent open's classification now finds a durable resident).
    drop(opening_guard);
    // The response still matches attach/list rows exactly: prefer a
    // fresh get_state, but a degraded one falls back to the
    // authoritative create summary instead of failing the spawn (the
    // session is durable at this point; the child is healthy).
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
    // The new session joins the agent roster immediately (subscribers
    // see the roster_update before their next list) — as an
    // authoritative pull write, so its embedded counter raises the
    // stale-delta watermark for the resident.
    self
      .write_roster_summary_for_resident(&resident, &summary)
      .await;
    // The new root's passive family renders immediately from the
    // ledger edges - no transcript read on the event path - then one
    // bounded background hydration fills each newly seeded row's
    // durable display fields (cwd, model, thinking level) and
    // publishes them as one update. A fresh session has no family;
    // the guards skip every row another surface already seeded. The
    // root is the CREATE response's session file (the authoritative
    // durable path, exactly what admission reads): a get_state that
    // answers mid-replay without its session file must not skip a
    // resume's family, and a live get_state file that differs is
    // still the same session.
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

  /// Reserve a subagent spawn's name for the whole fresh-launch admission
  /// (TS #2396 `createRlmSubagentRuntime`): the reservation spans the
  /// availability re-assert, the worker launch, and the durable ledger
  /// admission, and the guard releases the key when the create ends,
  /// whatever its outcome. Creates that do not reserve - a root create,
  /// or an open that reuses a live worker above - answer `None` and keep
  /// the plain live check (TS reserves names only on the subagent
  /// admission path); a racing same-name admission of the same parent
  /// scope fails the create with the TS unavailability error.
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

/// The name scope of a named create: subagent creates share their parent's
/// scope at their depth, while root creates share the depth-0 root scope.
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

/// One resident's roster identity for the `list --all` merge.
struct ResidentRoot {
  session_file: PathBuf,
  summary: Value,
  active_session_id: String,
}

pub(super) fn saved_session_summary(info: &crate::session_store::SessionInfo) -> Value {
  let mut row = json!({
      "id": info.id,
      // TS `inactiveLifecycleForSession`: archived/crash markers stay
      // archived; everything else is live once a message exists, draft
      // otherwise.
      "lifecycle": crate::rlm_roster::inactive_lifecycle(info),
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
  // TS `summaryForInactiveSession` publishes the header binding: the
  // parent path only when one is recorded (TS's `undefined` is omitted).
  insert_optional(
    &mut row,
    "parentSessionPath",
    info
      .parent_session_path
      .as_ref()
      .map(|parent| json!(parent)),
  );
  // The persisted thinking level rides every saved-session summary row
  // (the durable `thinking_level_change` entry): the agents-view Model
  // column renders "model:level" for sessions without a live worker,
  // top-level and subagent alike.
  insert_optional(
    &mut row,
    "thinkingLevel",
    info.thinking_level.as_ref().map(|level| json!(level)),
  );
  // TS `summaryForInactiveSession` publishes the scan's own-usage
  // summary: the agents-view roster record reads it before the saved
  // catalog row's (own cost `daemon.usage ?? saved.usage`). The child's
  // own row carries the child spend, so rollups never double count.
  insert_optional(
    &mut row,
    "usage",
    info.usage.as_ref().map(|usage| json!(usage)),
  );
  row
}

/// Insert `value` under `key` when present; absent optional fields stay
/// omitted from the summary object.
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

/// A streamed saved-session row frame, decorated with the addressed session
/// when the request names one.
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

/// A saved-session scan progress frame, decorated with the addressed session
/// when the request names one.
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

/// Saved-session row (port of `serializeSavedSessionInfo`).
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
      // The scan's capped transcript corpus (TS `allMessagesText`): the
      // agents-view full-transcript search field.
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
  // TS `serializeSavedSessionInfo` publishes the scan's own-usage
  // summary: the agents-view spend columns and the archived-row
  // keep-condition read `saved.usage.cost`. The child's own row
  // carries the child spend, so rollups never double count.
  insert_optional(
    &mut row,
    "usage",
    info.usage.as_ref().map(|usage| json!(usage)),
  );
  // TS #2506 `serializeSavedSessionInfo`'s optional
  // `deletedDescendantUsage`: the recursive spend of ledger-tombstoned
  // descendants (the listing arm attaches it from the spawn ledger's
  // bucket). The agents-view recursive cost rollup adds it to this
  // row's own cost — the deleted child keeps no row anywhere, its
  // spend bills here exactly once.
  insert_optional(
    &mut row,
    "deletedDescendantUsage",
    info
      .deleted_descendant_usage
      .as_ref()
      .map(|deleted| json!(deleted)),
  );
  // The persisted thinking level rides the catalog row too: the TUI merges
  // it into live summaries that lack one (the same enrichment as `model`).
  insert_optional(
    &mut row,
    "thinkingLevel",
    info.thinking_level.as_ref().map(|level| json!(level)),
  );
  row
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::backpressure::WORKER_INFLIGHT_CAPACITY;
  use crate::protocol::response_success;
  use crate::registry::{WorkerReply, WorkerRequest};
  use crate::supervisor::SupervisorOptions;
  use eukhe_types::daemon::DaemonWorkerDescriptor;

  struct PassiveReadProbe {
    reads: std::sync::atomic::AtomicUsize,
    pause: std::sync::Mutex<
      Option<(
        tokio::sync::oneshot::Sender<()>,
        std::sync::mpsc::Receiver<()>,
      )>,
    >,
  }

  static PASSIVE_READ_PROBES: std::sync::LazyLock<
    std::sync::Mutex<std::collections::HashMap<PathBuf, Arc<PassiveReadProbe>>>,
  > = std::sync::LazyLock::new(|| std::sync::Mutex::new(std::collections::HashMap::new()));

  pub(super) fn before_passive_read(file: &Path) {
    let probe = file
      .parent()
      .and_then(|parent| PASSIVE_READ_PROBES.lock().unwrap().get(parent).cloned());
    if let Some(probe) = probe {
      probe
        .reads
        .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
      let pause = probe.pause.lock().unwrap().take();
      if let Some((entered, released)) = pause {
        let _ = entered.send(());
        assert!(
          !matches!(
            released.recv_timeout(std::time::Duration::from_secs(1)),
            Err(std::sync::mpsc::RecvTimeoutError::Timeout)
          ),
          "the executor failed to release the passive reader"
        );
      }
    }
  }

  fn saved_family_fixture() -> (tempfile::TempDir, Arc<Supervisor>, PathBuf, [PathBuf; 3]) {
    use crate::supervisor_roster_seed::tests::{append_family_edge, write_display_file};
    let dir = tempfile::TempDir::new().expect("temp dir");
    let supervisor = Arc::new(supervisor(dir.path()));
    let sessions = dir.path().join("sessions");
    let artifacts = dir.path().join("artifacts");
    std::fs::create_dir_all(&sessions).expect("sessions");
    std::fs::create_dir_all(&artifacts).expect("artifacts");
    let root = sessions.join("root.jsonl");
    let child = artifacts.join("child.jsonl");
    let grandchild = artifacts.join("grandchild.jsonl");
    for file in [&root, &child, &grandchild] {
      write_display_file(file, "/project");
    }
    for (id, parent, child) in [
      ("child", &root, &child),
      ("grandchild", &child, &grandchild),
    ] {
      append_family_edge(&supervisor.options.agent_dir, &sessions, id, parent, child);
    }
    (dir, supervisor, sessions, [root, child, grandchild])
  }

  fn resident(worker_id: &str, session_file: Option<&Path>) -> Arc<ResidentWorker> {
    let mut descriptor = json!({
        "version": 2,
        "workerId": worker_id,
        "pid": 0,
        "socketPath": "/tmp/none.sock",
        "recoveryJournalPath": "/tmp/none.jsonl",
        "supervisorSocketPath": "/tmp/none.sock",
        "authenticationToken": "test",
        "rootActiveSessionId": "none",
        "createdAt": "2026-09-26T00:00:00Z",
        "updatedAt": "2026-09-26T00:00:00Z",
        "lifecycle": "ready",
        "createCommand": {},
        "consecutiveFailures": 0,
    });
    if let Some(session_file) = session_file {
      descriptor["sessionFile"] = json!(session_file.to_string_lossy());
    }
    let descriptor: DaemonWorkerDescriptor =
      serde_json::from_value(descriptor).expect("descriptor");
    ResidentWorker::new(
      worker_id.to_string(),
      descriptor,
      PathBuf::from("/tmp/none.descriptor.json"),
    )
  }

  async fn wedged_worker(
    resident: &Arc<ResidentWorker>,
  ) -> tokio::sync::mpsc::Receiver<WorkerRequest> {
    let (cmd_tx, cmd_rx) = tokio::sync::mpsc::channel::<WorkerRequest>(WORKER_INFLIGHT_CAPACITY);
    *resident.cmd_tx.lock().await = Some(cmd_tx);
    cmd_rx
  }

  async fn responsive_worker(resident: &Arc<ResidentWorker>, state: Value) {
    let (cmd_tx, mut cmd_rx) =
      tokio::sync::mpsc::channel::<WorkerRequest>(WORKER_INFLIGHT_CAPACITY);
    *resident.cmd_tx.lock().await = Some(cmd_tx);
    let responder = Arc::clone(resident);
    tokio::spawn(async move {
      while let Some(request) = cmd_rx.recv().await {
        let reply = responder.pending.lock().await.remove(&request.request_id);
        if let Some(reply) = reply {
          let _ = reply.send(WorkerReply::Typed(response_success(
            Some(&request.request_id),
            &request.command_type,
            Some(state.clone()),
          )));
        }
      }
    });
  }

  fn supervisor(dir: &Path) -> Supervisor {
    Supervisor::new(SupervisorOptions {
      socket_path: dir.join("daemon.sock"),
      agent_dir: dir.join("agent"),
    })
    .expect("supervisor")
  }

  #[tokio::test(start_paused = true)]
  async fn a_wedged_resident_does_not_hold_the_all_true_list_past_the_client_deadline() {
    let dir = tempfile::TempDir::new().expect("temp dir");
    let supervisor = Arc::new(supervisor(dir.path()));
    let wedged = resident("w-wedged", Some(&dir.path().join("w-wedged.jsonl")));
    let _wedged_rx = wedged_worker(&wedged).await;
    supervisor.registry.insert(Arc::clone(&wedged)).await;
    let healthy = resident("w-healthy", Some(&dir.path().join("w-healthy.jsonl")));
    let state = json!({ "id": "w-healthy", "lifecycle": "live", "sessionName": "healthy-name" });
    responsive_worker(&healthy, state).await;
    supervisor.registry.insert(Arc::clone(&healthy)).await;

    let start = tokio::time::Instant::now();
    let rows = supervisor.handle_list(Some(true), None, None).await;
    let response = list_response("l1", "list", rows);
    let elapsed = start.elapsed();

    assert!(response.success);
    let rows = response
      .data
      .expect("sessions data")
      .get("sessions")
      .and_then(Value::as_array)
      .cloned()
      .expect("session rows");
    let wedged_row = rows
      .iter()
      .find(|row| row.get("id").and_then(Value::as_str) == Some("w-wedged"))
      .expect("wedged row");
    assert_eq!(
      wedged_row.get("lifecycle").and_then(Value::as_str),
      Some("recovering")
    );
    let healthy_row = rows
      .iter()
      .find(|row| row.get("id").and_then(Value::as_str) == Some("w-healthy"))
      .expect("healthy row");
    assert_eq!(
      healthy_row.get("sessionName").and_then(Value::as_str),
      Some("healthy-name")
    );
    assert!(
      elapsed < std::time::Duration::from_millis(ROUTE_TIMEOUT_MS),
      "one wedged resident held the list for {elapsed:?}"
    );
  }

  #[tokio::test(start_paused = true)]
  async fn a_named_create_name_check_does_not_wait_out_the_client_deadline_behind_a_wedged_resident(
  ) {
    let dir = tempfile::TempDir::new().expect("temp dir");
    let supervisor = Arc::new(supervisor(dir.path()));
    let wedged = resident("w-wedged", None);
    let _wedged_rx = wedged_worker(&wedged).await;
    supervisor.registry.insert(Arc::clone(&wedged)).await;

    let start = tokio::time::Instant::now();
    let verdict = supervisor
      .assert_session_name_available(&create_name_scope("fresh-name", None))
      .await;
    let elapsed = start.elapsed();

    assert!(verdict.is_ok(), "an unreachable resident is skipped");
    assert!(
      elapsed < std::time::Duration::from_millis(ROUTE_TIMEOUT_MS),
      "the name check waited {elapsed:?} behind one wedged resident"
    );
  }

  #[tokio::test(flavor = "current_thread")]
  async fn saved_family_blocking_read_keeps_heartbeat_live_and_cancels_between_children() {
    let (_dir, supervisor, sessions, files) = saved_family_fixture();
    let (entered, waiting) = tokio::sync::oneshot::channel();
    let (release, released) = std::sync::mpsc::channel();
    let probe = Arc::new(PassiveReadProbe {
      reads: std::sync::atomic::AtomicUsize::new(0),
      pause: std::sync::Mutex::new(Some((entered, released))),
    });
    let artifacts = files[1].parent().unwrap().canonicalize().unwrap();
    PASSIVE_READ_PROBES
      .lock()
      .unwrap()
      .insert(artifacts.clone(), Arc::clone(&probe));
    let (stream, consumer) = mpsc::channel(16);
    let request = tokio::spawn(async move {
      supervisor
        .handle_saved_session_list(
          Some("/project"),
          Some(&sessions.to_string_lossy()),
          None,
          &json!("all"),
          "saved",
          &stream,
        )
        .await
    });
    tokio::time::timeout(std::time::Duration::from_secs(1), waiting)
      .await
      .expect("first passive read starts")
      .expect("read gate");
    tokio::time::timeout(std::time::Duration::from_secs(1), async {
      tokio::time::sleep(std::time::Duration::from_millis(1)).await;
    })
    .await
    .expect("single-thread executor heartbeat");
    drop(consumer);
    release.send(()).expect("release passive read");
    let result = tokio::time::timeout(std::time::Duration::from_secs(1), request)
      .await
      .expect("cancelled scan finishes")
      .expect("request task");
    assert!(
      result.is_err(),
      "a cancelled scan must not publish partial authoritative rows"
    );
    assert_eq!(probe.reads.load(std::sync::atomic::Ordering::Relaxed), 1);
    PASSIVE_READ_PROBES.lock().unwrap().remove(&artifacts);
  }

  #[tokio::test]
  async fn saved_family_stream_order_matches_final_rows_and_keeps_deleted_usage() {
    use crate::rlm_ledger::{RlmLedgerDeleteReason, RlmSpawnInput};
    use crate::session_usage::SessionUsageSummary;
    let (_dir, supervisor, sessions, files) = saved_family_fixture();
    let ledger = supervisor
      .rlm_spawn_ledger_for(Some(&sessions.to_string_lossy()))
      .await
      .unwrap();
    let deleted = files[1].with_file_name("deleted.jsonl");
    ledger
      .append_spawn(&RlmSpawnInput {
        child_id: "deleted".to_string(),
        parent: files[1].to_string_lossy().to_string(),
        child: deleted.to_string_lossy().to_string(),
        depth: 2,
        name: "deleted".to_string(),
      })
      .unwrap();
    ledger
      .append_delete_with_usage(
        "deleted",
        &deleted.to_string_lossy(),
        RlmLedgerDeleteReason::User,
        &SessionUsageSummary {
          input_tokens: 7,
          output_tokens: 3,
          cost: 0.25,
        },
      )
      .unwrap();
    let (stream, mut consumer) = mpsc::channel(16);
    let rows = supervisor
      .handle_saved_session_list(
        Some("/project"),
        Some(&sessions.to_string_lossy()),
        None,
        &json!("all"),
        "saved",
        &stream,
      )
      .await
      .expect("saved family");
    let mut streamed = Vec::new();
    while let Ok((frames, _)) = consumer.try_recv() {
      for frame in frames {
        if let Outbound::Line(value) = frame {
          if value["type"] == "session_list_item" {
            streamed.push(value["session"]["path"].clone());
          }
        }
      }
    }
    let paths: Vec<_> = rows.iter().map(|row| row["path"].clone()).collect();
    assert_eq!(
      streamed, paths,
      "stream and final response keep the same family order"
    );
    assert_eq!(
      paths,
      files
        .iter()
        .map(|file| json!(file.to_string_lossy()))
        .collect::<Vec<_>>()
    );
    assert_eq!(rows[1]["deletedDescendantUsage"]["inputTokens"], 7);
    assert_eq!(rows[1]["deletedDescendantUsage"]["cost"], 0.25);
    assert!(rows[2].get("deletedDescendantUsage").is_none());
  }
}
