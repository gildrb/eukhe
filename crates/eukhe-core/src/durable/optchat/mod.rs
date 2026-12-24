mod docs;
mod lines;
mod logger;
pub(crate) mod request;
mod tools;

#[cfg(test)]
mod tests;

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

use super::autonomous::read_doc;
use super::{EukheSettings, HarnessCell, HostDeps};
use crate::memory::{Memory, MemoryRole};
use logger::LoggerLink;

/// The call pinned for `conversation` (`eukhe.optchat.call`): the view
/// its requests lead the transcript with. `None` before the session
/// commits one -- a fresh conversation; the pin's `pieces` are empty
/// while the transcript holds every message, so a caller showing "what
/// the agent sees" shows nothing then.
///
/// # Errors
/// The harness cannot read the document.
pub async fn pinned_call(
  harness: &eukhe_durable::harness::Harness,
  conversation: eukhe_durable::types::ConversationId,
  cx: &eukhe_chord::context::Context,
) -> SessionResult<Option<CallState>> {
  read_doc(harness, &CALL_DOC, conversation, cx).await
}

/// The extension name.
pub const EXTENSION_NAME: &str = "eukhe.optchat";

/// The `eukhe.optchat` extension: in a session with chat memory its tools,
/// generation hooks and (root sessions) the chat logger, started when the
/// session opens; without, only the tools, whose memory reads refuse.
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
    Arc::clone(&deps.settings),
    deps.harness.clone(),
  );
  // Weakly: the extension's hooks own the chat memory.
  let _first_extension_wins = deps.optchat.set(Arc::downgrade(&chat));
  if chat.role == MemoryRole::Root {
    let logged = Arc::clone(&chat);
    deps.add_service(Box::new(move |opened| {
      async move {
        let handle = logged.start_logger(opened.harness).await?;
        let stop: super::ServiceStop = Box::new(move || handle.stop().boxed());
        Ok(Some(stop))
      }
      .boxed()
    }));
  }
  chat.extension()
}

/// One session's chat memory: shared by its hooks, tools, and logger.
pub(crate) struct OptChat {
  memory: Memory,
  role: MemoryRole,
  /// Scopes the logger's append keys (one scope per conversation).
  session_id: String,
  /// `memory.settleTimeoutMs`: how long a call waits for the view.
  settings: Arc<EukheSettings>,
  harness: HarnessCell,
  /// The running logger (root sessions, while open).
  logger: Mutex<Option<LoggerLink>>,
}

impl OptChat {
  pub(crate) fn new(
    memory: Memory,
    role: MemoryRole,
    session_id: String,
    settings: Arc<EukheSettings>,
    harness: HarnessCell,
  ) -> Arc<Self> {
    Arc::new(Self {
      memory,
      role,
      session_id,
      settings,
      harness,
      logger: Mutex::new(None),
    })
  }

  /// The extension: tools and hooks.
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

  /// Start the post-commit logger over `harness`.
  ///
  /// # Errors
  ///
  /// The cursors of the root conversations cannot be read or created.
  pub(crate) async fn start_logger(
    self: &Arc<Self>,
    harness: eukhe_durable::harness::Harness,
  ) -> SessionResult<logger::LoggerHandle> {
    logger::start(Arc::clone(self), harness).await
  }

  /// Wait until every entry of the root conversations that their runs
  /// do not hold back (everything before a run's start until its call
  /// pins its view) is in the chat log.
  async fn flush(&self, cx: &Context) -> SessionResult<()> {
    let Some(link) = self.link() else {
      return Err(SessionError::error("the chat logger is not running"));
    };
    link.flush(cx).await
  }

  /// Have the logger look at the committed state again.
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
