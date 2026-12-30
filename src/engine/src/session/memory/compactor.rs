use eukhe_ai::utils::text::MessageContent;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use eukhe_bend::rules::compactor::{open, Fin, Next, Reply};
use eukhe_types::pi_ai::{
  AssistantMessage, CacheBreakpoint, Context, Message, StopReason, TextContent, UserContent,
  UserContentBlock, UserMessage,
};

use super::prompts::compactor_system_prompt;
use super::{cut, view, CALL_DEADLINE, NODE, TRIES};

pub type SummarizerFuture =
  Pin<Box<dyn Future<Output = anyhow::Result<AssistantMessage>> + Send + 'static>>;

#[derive(Debug, Default)]
pub struct ResponseStarted(Option<tokio::sync::oneshot::Sender<()>>);

impl ResponseStarted {
  pub(crate) fn channel() -> (ResponseStarted, tokio::sync::oneshot::Receiver<()>) {
    let (sender, receiver) = tokio::sync::oneshot::channel();
    (ResponseStarted(Some(sender)), receiver)
  }

  pub fn signal(&mut self) {
    if let Some(sender) = self.0.take() {
      let _ = sender.send(());
    }
  }
}

pub trait Summarizer: Send + Sync {
  fn complete(&self, context: Context, started: ResponseStarted) -> SummarizerFuture;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct NodeRequest {
  pub context: String,
  pub task: String,
  pub input: String,
}

/// # Errors
pub(crate) async fn build_line(
  summarizer: &dyn Summarizer,
  request: &NodeRequest,
  timestamp: u64,
  started: ResponseStarted,
) -> anyhow::Result<String> {
  let line = match open(TRIES) {
    Next::Ends { fin, .. } => {
      return ended(fin, "", &request.input)
        .ok_or_else(|| anyhow::anyhow!("the compactor's line failed with no reply"));
    }
    Next::Asks(line) => line,
  };
  let mut blocks: Vec<UserContentBlock> = Vec::new();
  let pieces = view::pieces(&request.context);
  let marked = pieces.len() - 1;
  for (at, piece) in pieces.into_iter().enumerate() {
    blocks.push(text_block(
      piece,
      (at < marked).then_some(CacheBreakpoint::Ephemeral),
    ));
  }
  blocks.push(text_block(
    request.task.clone(),
    Some(CacheBreakpoint::Ephemeral),
  ));
  let context = Context {
    system_prompt: Some(compactor_system_prompt()),
    messages: vec![Message::User(UserMessage {
      content: UserContent::Blocks(blocks),
      timestamp,
    })],
    tools: None,
  };
  let call = summarizer.complete(context, started);
  let reply = match tokio::time::timeout(CALL_DEADLINE, call).await {
    Err(_) => Err(anyhow::anyhow!(
      "the compactor model did not answer within {} s",
      CALL_DEADLINE.as_secs()
    )),
    Ok(Err(error)) => Err(error),
    Ok(Ok(reply)) if matches!(reply.stop_reason, StopReason::Error | StopReason::Aborted) => {
      Err(anyhow::anyhow!(
        "the compactor model stopped with {:?}: {}",
        reply.stop_reason,
        reply.error_message.as_deref().unwrap_or("no error message")
      ))
    }
    Ok(Ok(reply)) => Ok(reply),
  };
  let (next, said, error) = match reply {
    Ok(reply) => {
      let said = reply.content.content_text("").trim().to_string();
      (line.read(NODE, Reply::Says(said.len())), said, None)
    }
    Err(error) => (line.read(NODE, Reply::Erred), String::new(), Some(error)),
  };
  match (next, error) {
    (Next::Ends { fin, .. }, error) => ended(fin, &said, &request.input).ok_or_else(|| {
      error.unwrap_or_else(|| anyhow::anyhow!("the compactor's line failed on a reply"))
    }),
    (Next::Asks(_), _) => Err(anyhow::anyhow!(
      "the compactor's line asked for a second call after its one try"
    )),
  }
}

fn ended(fin: Fin, said: &str, input: &str) -> Option<String> {
  match fin {
    Fin::Whole => Some(said.to_string()),
    Fin::CutReply => Some(cut(said).to_string()),
    Fin::CutBest | Fin::CutInput => Some(cut(input).to_string()),
    Fin::Lost => None,
  }
}

fn text_block(
  text: impl Into<Arc<str>>,
  cache_breakpoint: Option<CacheBreakpoint>,
) -> UserContentBlock {
  UserContentBlock::Text(TextContent {
    text: text.into(),
    text_signature: None,
    cache_breakpoint,
  })
}

#[cfg(test)]
pub(crate) mod tests;
