use std::sync::atomic::Ordering;
use std::sync::{Arc, Weak};

use eukhe_chord::context::BACKGROUND_CONTEXT;
use eukhe_core::providers::tiny::title::{generate_title, TitleOutcome, TitleRequest};
use eukhe_core::providers::tiny::TinyHome;

use super::{lock_core, HostedSession, Worker};

impl Worker {
  // Admission can publish the new user entry before the prepared title text arrives.
  pub(super) fn first_prompt_owner(&self) -> Option<Weak<Self>> {
    if self.scripted_models.get().is_some() || self.title_started.load(Ordering::SeqCst) {
      return None;
    }
    let core = lock_core(&self.core);
    let top_level = core.rlm_depth == 0
      && core.parent_session_id.is_none()
      && core.parent_active_session_id.is_none()
      && core.rlm_child_id.is_none();
    if !top_level || core.session_name.is_some() {
      return None;
    }
    if core
      .view
      .as_ref()
      .and_then(super::summary::first_message)
      .is_some()
    {
      return None;
    }
    self.this.get().cloned()
  }

  pub(super) fn start_title(self: &Arc<Self>, hosted: Arc<HostedSession>, message: &str) {
    let text = message.trim();
    if text.is_empty() || text.starts_with('/') || lock_core(&self.core).session_name.is_some() {
      return;
    }
    if self.title_started.swap(true, Ordering::SeqCst) {
      return;
    }
    let weak = Arc::downgrade(self);
    let text = text.to_owned();
    tokio::spawn(async move { title_session(weak, hosted, text).await });
  }
}

#[tracing::instrument(skip_all)]
async fn title_session(worker: Weak<Worker>, hosted: Arc<HostedSession>, message: String) {
  let deps = Arc::clone(hosted.deps());
  let settings = deps.settings.manager();
  let session_model = match hosted.main() {
    Ok(main) => match main.agent(&BACKGROUND_CONTEXT).await {
      Ok(agent) => agent
        .model
        .and_then(|model| deps.models.get_model(&model.provider, &model.model_id)),
      Err(_) => None,
    },
    Err(_) => None,
  };
  let worker_exe = match eukhe_core::providers::tiny::worker_exe() {
    Ok(exe) => exe,
    Err(error) => {
      eprintln!("eukhe-daemon worker: no session title: the eukhe executable is unknown: {error}");
      return;
    }
  };
  let home = TinyHome::under(&deps.agent_dir);
  let client = eukhe_core::providers::tiny::client(&deps.agent_dir, settings.cvars(), worker_exe);
  let outcome = generate_title(TitleRequest {
    first_message: &message,
    cvars: settings.cvars(),
    home: &home,
    client: &client,
    models: &deps.models,
    session_model: session_model.as_ref(),
  })
  .await;
  let title = match outcome {
    Ok(TitleOutcome::Titled(title)) => title,
    Ok(TitleOutcome::Disabled | TitleOutcome::Unavailable | TitleOutcome::Empty) => return,
    Err(error) => {
      eprintln!("eukhe-daemon worker: no session title: {error}");
      return;
    }
  };
  let Some(worker) = worker.upgrade() else {
    return;
  };
  let _rename = worker.rename_gate.lock().await;
  let current = worker
    .session
    .get()
    .is_some_and(|current| Arc::ptr_eq(&current, &hosted));
  let named = lock_core(&worker.core).session_name.is_some();
  if !current || named {
    return;
  }
  if let Err(error) = worker.commit_session_name(&hosted, &title).await {
    eprintln!("eukhe-daemon worker: the session title failed to commit: {error}");
  }
}
