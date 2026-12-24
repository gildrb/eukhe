use crate::catalog::{CatalogModel, ChatTemplate, ModelKind};
use crate::engine::Engine;
use crate::protocol::{ChatReply, ChatRequest, StopReason, WorkerFailure};

pub static ECHO: CatalogModel = CatalogModel {
  id: "echo",
  title: "Echo (tests)",
  kind: ModelKind::Text {
    template: ChatTemplate::ChatMl,
  },
  roles: &[],
  files: &[],
};

pub const CRASH: &str = "crash";

pub struct Echo;

impl Engine for Echo {
  fn load(&mut self) -> Result<(), WorkerFailure> {
    Ok(())
  }

  fn chat(&mut self, request: &ChatRequest) -> Result<ChatReply, WorkerFailure> {
    let text = request
      .messages
      .last()
      .map_or_else(Default::default, |message| message.content.clone());
    if text == CRASH {
      std::process::exit(3);
    }
    Ok(ChatReply {
      text,
      stop: StopReason::Eos,
    })
  }
}
