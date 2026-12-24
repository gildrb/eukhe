use std::sync::Arc;

use eukhe_ai::types::SimpleStreamOptions;
use eukhe_ai::utils::context_tokens::model_tokenizer;
use eukhe_chord::context::Context;
use eukhe_types::pi_ai::{Message, Model, ModelThinkingLevel};
use futures::future::BoxFuture;
use futures::FutureExt;

use super::{Conversation, ConversationEntryQuery, Core};
use crate::entries::SYSTEM_ENTRY;
use crate::harness::context::read_context;
use crate::harness::live::run::timestamp;
use crate::harness::live::LIVE_DOC;
use crate::harness::prompt::{next_system_entries, replay_sections, system_cache_breakpoint};
use crate::harness::provider::session_provider_session_id;
use crate::harness::types::{Agent, ContextView, PromptInput};
use crate::session::SessionResult;
use crate::types::{EntryId, EntryQuery};

pub struct Continuation {
  pub model: Model,
  pub messages: Vec<Message>,
  pub options: SimpleStreamOptions,
}

impl Conversation {
  #[must_use]
  pub fn continuation(
    &self,
    cx: &Context,
  ) -> BoxFuture<'static, SessionResult<Option<Continuation>>> {
    let core = Arc::clone(self.core());
    let conversation = self.clone();
    let cx = cx.clone();
    async move {
      let agent = Arc::new(conversation.agent(&cx).await?);
      let Some(model) = agent.model.as_ref().and_then(|reference| {
        core
          .options
          .models
          .get_model(&reference.provider, &reference.model_id)
      }) else {
        return Ok(None);
      };
      prepare_system(&core, &conversation, &agent, &model, &cx).await?;
      let id = conversation.id();
      let ContextView { messages, .. } = read_context(&core.session, id, &cx, None).await?;
      let messages: Vec<Message> = messages.into_iter().map(Arc::unwrap_or_clone).collect();
      let mut options = Core::settings(&core.options).stream.simple_stream_options();
      options.stream.session_id = Some(session_provider_session_id(&core.session, id, &cx).await?);
      options.reasoning = agent.thinking_level.reasoning();
      options.disable_reasoning = matches!(agent.thinking_level, ModelThinkingLevel::Off);
      options.stream.system_cache_breakpoint = system_cache_breakpoint(&agent.sections, &messages);
      Ok(Some(Continuation {
        model,
        messages,
        options,
      }))
    }
    .boxed()
  }
}

async fn prepare_system(
  core: &Arc<Core>,
  conversation: &Conversation,
  agent: &Arc<Agent>,
  model: &Model,
  cx: &Context,
) -> SessionResult<()> {
  let id = conversation.id();
  let tail = newest_entry(conversation, cx).await?;
  let view = read_context(&core.session, id, cx, None).await?;
  let env = match core.build_env(id, cx).await {
    Ok(env) => env,
    Err(error) if cx.aborted() => return Err(error),
    Err(error) => {
      (core.report)(error);
      None
    }
  };
  let input = PromptInput {
    conversation_id: id,
    agent: Arc::clone(agent),
    tokenizer: model_tokenizer(model),
    env,
    shown: replay_sections(&view.messages),
    read: Arc::new(core.session.clone()),
  };
  let report = |error| {
    (core.report)(error);
    Ok(())
  };
  let entries = next_system_entries(&input, &view, &report, timestamp((core.now)())?, cx).await?;
  if entries.is_empty() {
    return Ok(());
  }
  core
    .session
    .commit(
      move |tx| async move {
        let idle = tx.doc(&LIVE_DOC, id).await?.get("run")?.is_none();
        let unchanged = tx
          .scan_entries(EntryQuery::new(id), 1, None)
          .await?
          .items
          .first()
          .map(|entry| entry.id)
          == tail;
        if idle && unchanged {
          for entry in entries {
            tx.append_typed_entry(&SYSTEM_ENTRY, id, entry).await?;
          }
        }
        Ok(())
      },
      cx,
    )
    .await
}

async fn newest_entry(conversation: &Conversation, cx: &Context) -> SessionResult<Option<EntryId>> {
  Ok(
    conversation
      .entries(ConversationEntryQuery::default(), 1, None, cx)
      .await?
      .items
      .first()
      .map(|entry| entry.id),
  )
}
