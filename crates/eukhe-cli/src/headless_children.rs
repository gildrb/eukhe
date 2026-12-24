use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock, Weak};

use anyhow::Context as _;
use eukhe_bend::rules::agent_tree::Patch;
use eukhe_chord::context::BACKGROUND_CONTEXT;
use eukhe_core::child_workspace::ScopedHandback;
use eukhe_core::durable::children::{self as durable, RlmSubagentHost};
use eukhe_core::durable::{EukheSession, SessionConfig};
use eukhe_core::kernel::HostRequestHandlers;
use eukhe_daemon::headless_parent::{
  HeadlessParentError, HeadlessParentIdentity, HeadlessParentLink,
};
use eukhe_daemon::rlm_children::{
  durable_child_identities, ParentIdentity, SupervisorChildSessions,
};
use eukhe_daemon::supervisor_link::SupervisorLink;
use eukhe_types::ai::ModelThinkingLevel;

use crate::interactive_mode::{Launch, SupervisorLife};
use crate::mode::RunOptions;

const FAUX_CHILD_SCRIPT_ENV: &str = "EUKHE_FAUX_CHILD_SCRIPT";

pub(crate) struct HeadlessChildren {
  host: Arc<HeadlessChildHost>,
}

struct HeadlessChildHost {
  sessions: Arc<SupervisorChildSessions>,
  link: Arc<SupervisorLink>,
  socket_path: PathBuf,
  spawn_cwd: PathBuf,
  parent: HeadlessParentIdentity,
  session: OnceLock<Weak<EukheSession>>,
  supervisor: tokio::sync::OnceCell<Option<HeadlessParentLink>>,
}

impl HeadlessChildren {
  pub(crate) fn new(
    options: &RunOptions,
    session_id: &str,
    cwd: &Path,
    session_file: Option<&Path>,
    rlm_depth: u32,
    rlm_max_depth: u32,
  ) -> Self {
    let socket_path = eukhe_client::paths::resolve_daemon_socket_path(
      options.daemon_socket.as_deref().map(Path::new),
    );
    let link = Arc::new(SupervisorLink::new(socket_path.clone()));
    let sessions = Arc::new(SupervisorChildSessions::new(
      Arc::clone(&link),
      options.config.agent_dir.clone(),
      session_id.to_owned(),
    ));
    sessions.set_identity(ParentIdentity {
      rlm_depth,
      rlm_max_depth,
      model: None,
      cwd: Some(cwd.to_string_lossy().into_owned()),
      session_id: Some(session_id.to_owned()),
      session_file: session_file.map(|file| file.to_string_lossy().into_owned()),
      thinking: options
        .config
        .thinking
        .map(ModelThinkingLevel::wire_name)
        .map(str::to_owned),
      child_script: std::env::var_os(FAUX_CHILD_SCRIPT_ENV)
        .map(|script| script.to_string_lossy().into_owned()),
    });
    Self {
      host: Arc::new(HeadlessChildHost {
        sessions,
        link,
        socket_path,
        spawn_cwd: options.config.cwd.clone(),
        parent: HeadlessParentIdentity {
          session_id: session_id.to_owned(),
          session_name: None,
          session_file: session_file.map(Path::to_path_buf),
          cwd: cwd.to_path_buf(),
        },
        session: OnceLock::new(),
        supervisor: tokio::sync::OnceCell::new(),
      }),
    }
  }

  pub(crate) fn host(&self) -> Arc<dyn RlmSubagentHost> {
    Arc::clone(&self.host) as Arc<dyn RlmSubagentHost>
  }

  pub(crate) fn register_agent_messaging(&self, config: &mut SessionConfig) {
    let handlers = config
      .extra_host_handlers
      .get_or_insert_with(HostRequestHandlers::default);
    eukhe_daemon::headless_parent::register_agent_messaging(
      &self.host.link,
      &self.host.parent,
      &self.host.sessions,
      handlers,
    );
  }

  pub(crate) fn bind(&self, session: &Arc<EukheSession>) {
    let _first_bind_wins = self.host.session.set(Arc::downgrade(session));
    let sessions = &self.host.sessions;
    let weak = Arc::downgrade(session);
    sessions.set_parent_model_source(Arc::new(move || {
      let session = weak.upgrade();
      Box::pin(async move {
        let agent = session?.main().agent(&BACKGROUND_CONTEXT).await.ok()?;
        agent
          .model
          .map(|model| format!("{}/{}", model.provider, model.model_id))
      })
    }));
    let weak = Arc::downgrade(session);
    sessions.set_parent_cvar_family_source(Arc::new(move || {
      weak.upgrade().map_or_else(Vec::new, |session| {
        session.deps().settings.manager().cvars().family().to_vec()
      })
    }));
    let weak = Arc::downgrade(session);
    sessions.set_durable_children_source(Arc::new(move || {
      let session = weak.upgrade();
      Box::pin(async move {
        let Some(session) = session else {
          return Ok(Vec::new());
        };
        durable_child_identities(session.harness(), session.main().id(), &BACKGROUND_CONTEXT).await
      })
    }));
  }
}

impl HeadlessChildHost {
  #[tracing::instrument(level = "debug", skip_all, fields(socket = %self.socket_path.display()))]
  async fn supervised(&self) -> anyhow::Result<&SupervisorChildSessions> {
    self
      .supervisor
      .get_or_try_init(|| async {
        let exe = std::env::current_exe().context("resolve the eukhe executable")?;
        let (ready, launch) = crate::interactive_mode::ensure_daemon(
          &exe,
          eukhe_client::daemon_build::Build::THIS,
          &self.socket_path,
          &self.spawn_cwd,
          eukhe_client::daemon_build::Caller::Background,
          SupervisorLife::Caller,
          &|_: &str| {},
        )
        .await
        .with_context(|| {
          format!(
            "cannot start the daemon supervisor that hosts subagents on {}",
            self.socket_path.display()
          )
        })?;
        if let Some(notice) = ready.notice() {
          tracing::warn!("{notice}");
        }
        match launch {
          Launch::Started { pid } => tracing::debug!(
            pid,
            "started the subagent supervisor; it stops when this process exits"
          ),
          Launch::Found => {}
        }
        let session = self.session.get().cloned().unwrap_or_default();
        let parent = parent_registration(
          HeadlessParentLink::register(&self.link, self.parent.clone(), session).await,
        )
        .with_context(|| {
          format!(
            "cannot register the headless parent with the daemon supervisor on {}",
            self.socket_path.display()
          )
        })?;
        anyhow::Ok(parent)
      })
      .await?;
    Ok(self.sessions.as_ref())
  }
}

fn parent_registration(
  result: Result<HeadlessParentLink, HeadlessParentError>,
) -> anyhow::Result<Option<HeadlessParentLink>> {
  match result {
    Ok(link) => Ok(Some(link)),
    Err(HeadlessParentError::Refused(reason)) => {
      tracing::warn!(
          %reason,
          "this session's subagents cannot message it, and outlive a crash of this run"
      );
      Ok(None)
    }
    Err(error @ (HeadlessParentError::Link(_) | HeadlessParentError::TimedOut)) => {
      Err(error.into())
    }
  }
}

impl RlmSubagentHost for HeadlessChildHost {
  fn spawn(
    &self,
    request: durable::RlmChildSpawnRequest,
  ) -> durable::RlmHostFuture<'_, durable::RlmChildSession> {
    Box::pin(async move { self.supervised().await?.spawn(request).await })
  }

  fn prompt(&self, request: durable::RlmChildPromptRequest) -> durable::RlmHostFuture<'_, ()> {
    Box::pin(async move { self.supervised().await?.prompt(request).await })
  }

  fn wait_settled(
    &self,
    request: durable::RlmChildWaitRequest,
  ) -> durable::RlmHostFuture<'_, durable::RlmChildObservation> {
    Box::pin(async move { self.supervised().await?.wait_settled(request).await })
  }

  fn cancel(&self, request: durable::RlmChildCancelRequest) -> durable::RlmHostFuture<'_, ()> {
    Box::pin(async move { self.supervised().await?.cancel(request).await })
  }

  fn stop(&self, request: durable::RlmChildCancelRequest) -> durable::RlmHostFuture<'_, ()> {
    Box::pin(async move { self.supervised().await?.stop(request).await })
  }

  fn delete(&self, request: durable::RlmChildDeleteRequest) -> durable::RlmHostFuture<'_, ()> {
    Box::pin(async move { self.supervised().await?.delete(request).await })
  }

  fn list(&self) -> durable::RlmHostFuture<'_, Vec<durable::RlmChildListing>> {
    self.sessions.list()
  }

  fn rename(&self, request: durable::RlmRenameRequest) -> durable::RlmHostFuture<'_, ()> {
    Box::pin(async move {
      match &request.target {
                durable::RlmRenameTarget::Child { .. } => {
                    self.supervised().await?.rename(request).await
                }
                durable::RlmRenameTarget::Session { .. } => anyhow::bail!(
                    "rlm.rename can rename only this session's subagents: a headless session is not daemon-hosted"
                ),
            }
    })
  }

  fn hand_back(
    &self,
    request: durable::RlmChildHandbackRequest,
  ) -> durable::RlmHostFuture<'_, Option<ScopedHandback>> {
    Box::pin(async move { self.supervised().await?.hand_back(request).await })
  }

  fn check(
    &self,
    request: durable::RlmChildCheckRequest,
  ) -> durable::RlmHostFuture<'_, Option<durable::HandbackChecks>> {
    Box::pin(async move { self.supervised().await?.check(request).await })
  }

  fn close(&self, request: durable::RlmChildHandbackRequest) -> durable::RlmHostFuture<'_, ()> {
    Box::pin(async move { self.supervised().await?.close(request).await })
  }

  fn measure(
    &self,
    request: durable::RlmChildHandbackRequest,
  ) -> durable::RlmHostFuture<'_, Option<Patch>> {
    Box::pin(async move { self.supervised().await?.measure(request).await })
  }

  fn pause(&self, request: durable::RlmChildPauseRequest) -> durable::RlmHostFuture<'_, ()> {
    Box::pin(async move { self.supervised().await?.pause(request).await })
  }

  fn session_command(
    &self,
    request: durable::RlmChildCommandRequest,
  ) -> durable::RlmHostFuture<'_, ()> {
    Box::pin(async move { self.supervised().await?.session_command(request).await })
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn a_refused_parent_registration_keeps_the_children_running() {
    match parent_registration(Err(HeadlessParentError::Refused("unknown command".into()))) {
      Ok(None) => {}
      Ok(Some(_)) => panic!("a refused registration must not yield a link"),
      Err(error) => panic!("a refusal is compatibility, not an error: {error:#}"),
    }
  }

  #[test]
  fn a_timed_out_or_link_failed_parent_registration_surfaces_the_error() {
    let Err(timed_out) = parent_registration(Err(HeadlessParentError::TimedOut)) else {
      panic!("a timeout must surface an error");
    };
    assert!(timed_out.to_string().contains("did not answer"));
    let Err(link) = parent_registration(Err(HeadlessParentError::Link(anyhow::anyhow!(
      "socket closed"
    )))) else {
      panic!("a link failure must surface an error");
    };
    assert!(link.to_string().contains("socket closed"));
  }
}
