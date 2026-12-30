use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use eukhe_chord::context::{Context, BACKGROUND_CONTEXT};
use eukhe_core::storage::{read_session_cwd, SessionLocation};
use eukhe_durable::harness::types::{AgentChange, ConversationAbortOptions, FieldChange};
use serde_json::{json, Value};

use crate::lease::canonical_session_path;
use crate::protocol::{CommandFailure, DaemonErrorInfo};
use crate::worker::{
  lock_core, CreateBudget, CreateParams, HostedSession, SessionCore, SessionSlot, Worker,
};

pub(crate) struct PreparedReplacement {
  params: CreateParams,
  agent_cwd: Option<String>,
}

pub(crate) struct SessionNavigation {
  session: SessionSlot,
  core: Arc<Mutex<SessionCore>>,
}

struct LiveIdentity {
  session_id: String,
  cwd: String,
  storage_dir: Option<PathBuf>,
  rlm_depth: u32,
  rlm_child_id: Option<String>,
  parent_active_session_id: Option<String>,
  parent_session_id: Option<String>,
  parent_session_path: Option<String>,
  child_script: Option<String>,
  prompt: eukhe_core::session::PromptConfig,
  cvar_family: Vec<eukhe_core::resources::settings::cvar::AgentLayer>,
}

impl SessionNavigation {
  pub(crate) fn new(session: SessionSlot, core: Arc<Mutex<SessionCore>>) -> Self {
    SessionNavigation { session, core }
  }

  fn live(&self) -> Result<LiveIdentity, CommandFailure> {
    let Some(hosted) = self.session.get() else {
      return Err(CommandFailure::plain("Session is still initializing"));
    };
    let core = lock_core(&self.core);
    Ok(LiveIdentity {
      session_id: core.session_id.clone(),
      cwd: core.cwd.clone(),
      storage_dir: hosted.storage_dir().map(Path::to_path_buf),
      rlm_depth: core.rlm_depth,
      rlm_child_id: core.rlm_child_id.clone(),
      parent_active_session_id: core.parent_active_session_id.clone(),
      parent_session_id: core.parent_session_id.clone(),
      parent_session_path: core.parent_session_path.clone(),
      child_script: core.child_script.clone(),
      prompt: core.prompt.clone(),
      cvar_family: hosted.deps().settings.agent().inherited().to_vec(),
    })
  }

  fn prepare_new_session(&self, agent_dir: &Path) -> Result<PreparedReplacement, CommandFailure> {
    let live = self.live()?;
    let session_dir = sessions_dir_of(live.storage_dir.as_deref(), agent_dir)?;
    let no_session = live.storage_dir.is_none();
    Ok(PreparedReplacement {
      params: replacement_params(live, None, no_session, session_dir, None),
      agent_cwd: None,
    })
  }

  async fn prepare_switch_session(
    &self,
    payload: &Value,
    agent_dir: &Path,
    cx: &Context,
  ) -> Result<PreparedReplacement, CommandFailure> {
    let live = self.live()?;
    let session_path = payload
      .get("sessionPath")
      .and_then(Value::as_str)
      .unwrap_or_default();
    let path = crate::paths::expand_tilde(session_path)?;
    if session_path.is_empty()
      || !crate::worker::durable_host::session_exists(&path).map_err(anyhow::Error::from)?
    {
      return Err(CommandFailure::plain(format!(
        "Session file not found: {}",
        path.display()
      )));
    }
    let location = SessionLocation::from_path(path);
    self
      .prepare_existing(live, &location, payload, agent_dir, cx)
      .await
  }

  pub(crate) fn prepare_fork(
    &self,
    forked: PathBuf,
    agent_dir: &Path,
  ) -> Result<PreparedReplacement, CommandFailure> {
    let live = self.live()?;
    let session_dir = sessions_dir_of(Some(&forked), agent_dir)?;
    let source = live.session_id.clone();
    let mut params = replacement_params(live, Some(forked), false, session_dir, None);
    params.budget = CreateBudget::Share { source };
    Ok(PreparedReplacement {
      params,
      agent_cwd: None,
    })
  }

  async fn prepare_import_jsonl(
    &self,
    payload: &Value,
    agent_dir: &Path,
    cx: &Context,
  ) -> Result<PreparedReplacement, CommandFailure> {
    let input_path = payload
      .get("inputPath")
      .and_then(Value::as_str)
      .unwrap_or_default();
    let input = Path::new(input_path);
    if !input.is_file() {
      let file_path = input.display().to_string();
      return Err(CommandFailure {
        message: format!("File not found: {file_path}"),
        error_info: Some(DaemonErrorInfo::SessionImportFileNotFound { file_path }),
      });
    }
    let live = self.live()?;
    let sessions_dir = sessions_dir_of(live.storage_dir.as_deref(), agent_dir)?;
    let Some(stem) = input
      .file_stem()
      .and_then(|stem| stem.to_str())
      .filter(|stem| !stem.is_empty())
    else {
      return Err(::core::convert::Into::into({
        CommandFailure::plain(format!("Invalid session file name: {}", input.display()))
      }));
    };
    let target = sessions_dir.join(format!("{stem}.jsonl"));
    let in_place = canonical_session_path(&target) == canonical_session_path(input);
    if !in_place {
      let storage_dir = sessions_dir.join(stem);
      if !eukhe_core::storage::can_import(&target, &storage_dir).map_err(anyhow::Error::from)? {
        return Err(CommandFailure::plain(format!(
          "Cannot import {}: session {stem} already exists at {}",
          input.display(),
          storage_dir.display()
        )));
      }
      std::fs::create_dir_all(&sessions_dir)
        .map_err(anyhow::Error::from)
        .and_then(|()| publish_import_copy(input, &target))
        .map_err(|error| CommandFailure::plain(format!("{error:#}")))?;
    }
    let location = SessionLocation::Legacy(target);
    self
      .prepare_existing(live, &location, payload, agent_dir, cx)
      .await
  }

  async fn prepare_existing(
    &self,
    live: LiveIdentity,
    location: &SessionLocation,
    payload: &Value,
    agent_dir: &Path,
    cx: &Context,
  ) -> Result<PreparedReplacement, CommandFailure> {
    let cwd_override = payload
      .get("cwdOverride")
      .and_then(Value::as_str)
      .filter(|cwd| !cwd.is_empty());
    let stored = read_session_cwd(location, cx)
      .await
      .filter(|cwd| !cwd.is_empty());
    let agent_cwd = cwd_override
      .filter(|cwd| stored.as_deref() != Some(*cwd))
      .map(str::to_owned);
    let cwd = agent_cwd.clone().or(stored);
    if let Some(cwd) = cwd.as_deref().filter(|cwd| !Path::new(cwd).is_dir()) {
      let path = location.path().display().to_string();
      return Err(CommandFailure {
                    message: format!(
                        "Stored session working directory does not exist: {cwd}\nSession file: {path}\nCurrent working directory: {}",
                        live.cwd
                    ),
                    error_info: Some(DaemonErrorInfo::MissingSessionCwd {
                        issue: json!({
                            "sessionFile": path,
                            "sessionCwd": cwd,
                            "fallbackCwd": live.cwd,
                        }),
                    }),
                });
    }
    let session_dir = sessions_dir_of(Some(&location.storage_dir()), agent_dir)?;
    Ok(PreparedReplacement {
      params: replacement_params(
        live,
        Some(location.path().to_path_buf()),
        false,
        session_dir,
        cwd,
      ),
      agent_cwd,
    })
  }
}

/// # Errors
fn sessions_dir_of(storage_dir: Option<&Path>, agent_dir: &Path) -> anyhow::Result<PathBuf> {
  if let Some(dir) = storage_dir.and_then(Path::parent) {
    Ok(dir.to_path_buf())
  } else {
    crate::paths::sessions_dir(agent_dir)
  }
}

/// # Errors
fn publish_import_copy(source: &Path, destination: &Path) -> anyhow::Result<()> {
  use anyhow::Context as _;
  let Some(name) = destination.file_name() else {
    return Err(::core::convert::Into::into(anyhow::anyhow!(
      "invalid import destination {}",
      destination.display()
    )));
  };
  let mut temp_name = std::ffi::OsString::from(".");
  temp_name.push(name);
  temp_name.push(format!(".import-{}.tmp", uuid::Uuid::new_v4().simple()));
  let temp = destination.with_file_name(temp_name);
  let published = std::fs::copy(source, &temp)
    .with_context(|| format!("copy {} to {}", source.display(), temp.display()))
    .and_then(|_| {
      std::fs::File::open(&temp)
        .and_then(|file| file.sync_all())
        .with_context(|| format!("sync {}", temp.display()))
    })
    .and_then(|()| match std::fs::hard_link(&temp, destination) {
      Ok(()) => Ok(()),
      Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
        let existing =
          std::fs::read(destination).with_context(|| format!("read {}", destination.display()))?;
        let copied = std::fs::read(&temp).with_context(|| format!("read {}", temp.display()))?;
        anyhow::ensure!(
          existing == copied,
          "session file {} already exists",
          destination.display()
        );
        Ok(())
      }
      Err(error) => Err(error)
        .with_context(|| format!("publish {} at {}", temp.display(), destination.display())),
    });
  let removed = match std::fs::remove_file(&temp) {
    Ok(()) => Ok(()),
    Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
    Err(error) => Err(error).with_context(|| format!("remove {}", temp.display())),
  };
  published.and(removed)
}

fn replacement_params(
  live: LiveIdentity,
  session_path: Option<PathBuf>,
  no_session: bool,
  session_dir: PathBuf,
  cwd: Option<String>,
) -> CreateParams {
  CreateParams {
    acceptance: None,
    session_path,
    no_session,
    name: None,
    model: None,
    thinking: None,
    cwd: cwd.unwrap_or(live.cwd),
    session_dir,
    session_id: None,
    rlm_depth: Some(live.rlm_depth),
    rlm_max_depth: None,
    rlm_child_id: live.rlm_child_id,
    worker: false,
    parent_active_session_id: live.parent_active_session_id,
    parent_session_id: live.parent_session_id,
    parent_session_path: live.parent_session_path,
    tree: None,
    child_script: live.child_script,
    model_patterns: None,
    spawned_by_request_id: None,
    prompt: live.prompt,
    autonomous: None,
    cvar_family: Some(live.cvar_family),
    budget: CreateBudget::Keep,
    stored_work: eukhe_core::session::StoredWork::Resume,
  }
}

fn needs_exclusive_reopen(params: &CreateParams, live: &HostedSession) -> bool {
  let (Some(path), Some(dir)) = (params.session_path.as_deref(), live.storage_dir()) else {
    return false;
  };
  let (id, target) = crate::worker::durable_host::storage_for_path(path);
  id == live.session_id() || canonical_session_path(&target) == canonical_session_path(dir)
}

impl Worker {
  pub(crate) async fn begin_session_replacement(
    &self,
  ) -> Result<tokio::sync::MutexGuard<'_, ()>, CommandFailure> {
    let gate = self.replacement_gate.lock().await;
    if !lock_core(&self.core).pinned_client_ids.is_empty() {
      return Err(CommandFailure::plain(
        "Cannot replace this session while a client is attached to its saved identity",
      ));
    }
    Ok(gate)
  }

  async fn run_session_replacement(
    &self,
    prepare: impl Future<Output = Result<PreparedReplacement, CommandFailure>>,
  ) -> Result<Value, CommandFailure> {
    let _replacement_gate = self.begin_session_replacement().await?;
    self.ready_session()?;
    let mut prepared = prepare.await?;
    prepared
      .params
      .fill_stored_lineage(&eukhe_chord::context::BACKGROUND_CONTEXT)
      .await?;
    self.replace_session_locked(prepared).await?;
    Ok(json!({ "cancelled": false }))
  }

  pub(crate) async fn replace_session_locked(
    &self,
    prepared: PreparedReplacement,
  ) -> Result<(), CommandFailure> {
    let cx = BACKGROUND_CONTEXT.clone();
    let live = self.ready_session()?;
    if !needs_exclusive_reopen(&prepared.params, &live) {
      return self.install_replacement(prepared, Some(&live), &cx).await;
    }
    let mut previous = self.navigation.live()?;
    let dir = sessions_dir_of(previous.storage_dir.as_deref(), &self.config.agent_dir)?;
    let path = previous.storage_dir.take();
    self.retire_session(&live, &cx).await?;
    drop(live);
    self.close_hosted_session().await;
    let Err(mut failure) = self.install_replacement(prepared, None, &cx).await else {
      return Ok(());
    };
    if self.session.get().is_none() {
      let restore = PreparedReplacement {
        params: replacement_params(previous, path, false, dir, None),
        agent_cwd: None,
      };
      if let Err(restore_error) = self.install_replacement(restore, None, &cx).await {
        failure.message = format!(
          "{}; restoring the previous session failed: {}",
          failure.message, restore_error.message
        );
      }
    }
    Err(failure)
  }

  async fn install_replacement(
    &self,
    prepared: PreparedReplacement,
    to_retire: Option<&HostedSession>,
    cx: &Context,
  ) -> Result<(), CommandFailure> {
    let hosted = self.open_hosted(&prepared.params, cx).await?;
    let configured_and_retired = async {
      if let Some(cwd) = prepared.agent_cwd {
        hosted
          .main()?
          .configure(
            AgentChange {
              cwd: FieldChange::Set(cwd),
              ..AgentChange::default()
            },
            cx,
          )
          .await?;
      }
      if let Some(live) = to_retire {
        self.retire_session(live, cx).await?;
      }
      Ok::<_, CommandFailure>(())
    }
    .await;
    if let Err(error) = configured_and_retired {
      if let Err(close) = hosted.close(cx).await {
        eprintln!("eukhe-daemon worker: closing the unused replacement failed: {close}");
      }
      return Err(error);
    }
    self.install_hosted(hosted, &prepared.params, cx).await?;
    self.reseed_service_tier_for_replacement();
    self.bind_scheduled_jobs().await?;
    let (busy, session_ref) = {
      let core = lock_core(&self.core);
      (core.is_busy(), Worker::herdr_session_ref(&core))
    };
    self
      .record_recovery(busy, "replace")
      .map_err(|error| CommandFailure::plain(format!("record replacement recovery: {error:#}")))?;
    self.push_roster_delta();
    self
      .herdr
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .session_started(busy, session_ref);
    Ok(())
  }

  async fn retire_session(&self, live: &HostedSession, cx: &Context) -> Result<(), CommandFailure> {
    self.tree_navigation.abort();
    let _watches = live
      .close_rlm_children(crate::rlm_children::ChildCloseReason::Replaced)
      .await
      .map_err(|error| CommandFailure::plain(format!("retire live session: {error:#}")))?;
    live
      .main()?
      .abort(ConversationAbortOptions { background: true }, cx)
      .await?;
    live.events_delivered().await;
    Ok(())
  }

  pub(crate) async fn handle_new_session(&self) -> Result<Value, CommandFailure> {
    self
      .run_session_replacement(async {
        self.navigation.prepare_new_session(&self.config.agent_dir)
      })
      .await
  }

  pub(crate) async fn handle_switch_session(
    &self,
    payload: &Value,
  ) -> Result<Value, CommandFailure> {
    self
      .run_session_replacement(self.navigation.prepare_switch_session(
        payload,
        &self.config.agent_dir,
        &BACKGROUND_CONTEXT,
      ))
      .await
  }

  pub(crate) async fn handle_import_jsonl(&self, payload: &Value) -> Result<Value, CommandFailure> {
    self
      .run_session_replacement(self.navigation.prepare_import_jsonl(
        payload,
        &self.config.agent_dir,
        &BACKGROUND_CONTEXT,
      ))
      .await
  }
}

#[cfg(test)]
mod tests;
