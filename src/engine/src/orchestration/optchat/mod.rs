mod docs;
mod lines;
mod logger;
pub(crate) mod request;
mod tools;

#[cfg(test)]
mod tests;

use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};

use eukhe_chord::context::Context;
use eukhe_durable::harness::define::{define_extension, hook};
use eukhe_durable::harness::types::{Extension, GenerationHooks};
use eukhe_durable::harness::GENERATION_TASK;
use eukhe_durable::session::{SessionError, SessionResult};
use futures::FutureExt;

pub use docs::{CallState, LoggedState, CALL_DOC, LOGGED_DOC};
pub(crate) use lines::{user_images, user_text};
pub(crate) use tools::agent_chat;

use crate::orchestration::autonomous::read_doc;
use crate::session::memory::{Memory, MemoryRole};
use crate::session::{EukheSettings, HarnessCell, HostDeps};
use logger::LoggerLink;

/// # Errors
pub async fn pinned_call(
  harness: &eukhe_durable::harness::Harness,
  conversation: eukhe_durable::types::ConversationId,
  cx: &eukhe_chord::context::Context,
) -> SessionResult<Option<CallState>> {
  Ok(
    read_doc(harness, &CALL_DOC, conversation, cx)
      .await?
      .filter(|call| call.thread.is_some()),
  )
}

pub const EXTENSION_NAME: &str = "eukhe.optchat";

#[must_use]
pub fn extension(deps: &Arc<HostDeps>) -> Arc<Extension> {
  let Some(memory) = deps.memory.clone() else {
    return define_extension(Extension {
      tools: tools::memory_tools(None),
      ..Extension::named(EXTENSION_NAME)
    });
  };
  let chat = OptChat::new(
    memory,
    deps.role.memory_role(),
    deps.session_id.clone(),
    deps.storage_dir.clone(),
    Arc::clone(&deps.settings),
    deps.harness.clone(),
  );
  let _first_extension_wins = deps.optchat.set(Arc::downgrade(&chat));
  if chat.role == MemoryRole::Root {
    let logged = Arc::clone(&chat);
    deps.add_service(Box::new(move |opened| {
      async move {
        let handle = logged.start_logger(opened.harness).await?;
        let stop: crate::session::ServiceStop = Box::new(move || handle.stop().boxed());
        Ok(Some(stop))
      }
      .boxed()
    }));
  }
  chat.extension()
}

pub(crate) struct OptChat {
  memory: Memory,
  role: MemoryRole,
  session_id: String,
  storage_dir: Option<PathBuf>,
  settings: Arc<EukheSettings>,
  harness: HarnessCell,
  logger: Mutex<Option<LoggerLink>>,
}

impl OptChat {
  pub(crate) fn new(
    memory: Memory,
    role: MemoryRole,
    session_id: String,
    storage_dir: Option<PathBuf>,
    settings: Arc<EukheSettings>,
    harness: HarnessCell,
  ) -> Arc<Self> {
    Arc::new(Self {
      memory,
      role,
      session_id,
      storage_dir,
      settings,
      harness,
      logger: Mutex::new(None),
    })
  }

  fn pin_thread(
    &self,
    conversation: eukhe_durable::types::ConversationId,
  ) -> SessionResult<String> {
    use sha2::Digest as _;
    let memory = self
      .memory
      .selected(Some(conversation))
      .map_err(|error| tools::memory_error(&error))?;
    let digest = sha2::Sha256::digest(memory.dir().as_os_str().as_encoded_bytes());
    Ok(format!("{digest:x}/{}/{conversation}", self.session_id))
  }

  pub(crate) fn extension(self: &Arc<Self>) -> Arc<Extension> {
    let chat = Arc::clone(self);
    let generation = GenerationHooks {
      before_request: Some(Arc::new(move |request, api, cx| {
        request::transform(Arc::clone(&chat), request.clone(), api.clone(), cx.clone()).boxed()
      })),
      ..GenerationHooks::default()
    };
    define_extension(Extension {
      tools: tools::memory_tools(Some(self.memory.clone())),
      hooks: vec![hook(&*GENERATION_TASK, generation)],
      ..Extension::named(EXTENSION_NAME)
    })
  }

  /// # Errors
  pub(crate) async fn start_logger(
    self: &Arc<Self>,
    harness: eukhe_durable::harness::Harness,
  ) -> SessionResult<logger::LoggerHandle> {
    logger::start(Arc::clone(self), harness).await
  }

  async fn flush(&self, cx: &Context) -> SessionResult<()> {
    let Some(link) = self.link() else {
      return Err(SessionError::error("the chat logger is not running"));
    };
    link.flush(cx).await
  }

  fn wake(&self) {
    if let Some(link) = self.link() {
      link.wake();
    }
  }

  fn link(&self) -> Option<LoggerLink> {
    self
      .logger
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .clone()
  }

  fn set_link(&self, link: Option<LoggerLink>) {
    *self.logger.lock().unwrap_or_else(PoisonError::into_inner) = link;
  }
}
