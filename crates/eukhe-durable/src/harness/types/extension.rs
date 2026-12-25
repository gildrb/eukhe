use std::any::Any;
use std::fmt;
use std::sync::Arc;

use eukhe_chord::context::Context;
use eukhe_tokens::Tokenizer;
use eukhe_types::pi_ai::IndexMap;
use futures::future::BoxFuture;

use super::agent::Agent;
use super::tools::ToolRegistration;
use crate::env::ExecutionEnv;
use crate::session::SessionResult;
use crate::tasks::AnyTask;
use crate::types::{ConversationId, DocumentReader};

#[derive(Clone)]
pub struct PromptInput {
  pub conversation_id: ConversationId,
  pub agent: Arc<Agent>,
  pub tokenizer: Arc<Tokenizer>,
  pub env: Option<Arc<dyn ExecutionEnv>>,
  pub shown: IndexMap<String, String>,
  pub read: Arc<dyn DocumentReader>,
}

impl fmt::Debug for PromptInput {
  fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
    formatter
      .debug_struct("PromptInput")
      .field("conversation_id", &self.conversation_id)
      .field("agent", &self.agent)
      .field("env", &self.env.is_some())
      .field("shown", &self.shown)
      .finish_non_exhaustive()
  }
}

pub type SectionRender = Arc<
  dyn Fn(&PromptInput, &Context) -> BoxFuture<'static, SessionResult<Option<String>>> + Send + Sync,
>;

#[derive(Clone)]
pub struct PromptSection {
  pub key: String,
  pub render: SectionRender,
  pub tag: Option<bool>,
  pub shared: bool,
}

impl fmt::Debug for PromptSection {
  fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
    formatter
      .debug_struct("PromptSection")
      .field("key", &self.key)
      .field("tag", &self.tag)
      .field("shared", &self.shared)
      .finish_non_exhaustive()
  }
}

pub type HookHandlers = Arc<dyn Any + Send + Sync>;

#[derive(Clone)]
pub struct HookRegistration {
  pub task: String,
  pub handlers: HookHandlers,
}

impl fmt::Debug for HookRegistration {
  fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
    formatter
      .debug_struct("HookRegistration")
      .field("task", &self.task)
      .finish_non_exhaustive()
  }
}

pub type ToolWrapper =
  Arc<dyn Fn(&Arc<ToolRegistration>) -> SessionResult<Arc<ToolRegistration>> + Send + Sync>;

pub type SectionWrapper =
  Arc<dyn Fn(&Arc<PromptSection>) -> SessionResult<Arc<PromptSection>> + Send + Sync>;

#[derive(Clone)]
pub enum Wrap {
  Tool {
    tool: String,
    wrap: ToolWrapper,
  },
  Section {
    section: String,
    wrap: SectionWrapper,
  },
}

impl fmt::Debug for Wrap {
  fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::Tool { tool, .. } => formatter
        .debug_struct("Wrap::Tool")
        .field("tool", tool)
        .finish_non_exhaustive(),
      Self::Section { section, .. } => formatter
        .debug_struct("Wrap::Section")
        .field("section", section)
        .finish_non_exhaustive(),
    }
  }
}

#[derive(Debug, Clone, Default)]
pub struct Extension {
  pub name: String,
  pub tools: Vec<Arc<ToolRegistration>>,
  pub sections: Vec<Arc<PromptSection>>,
  pub hooks: Vec<HookRegistration>,
  pub wraps: Vec<Wrap>,
  pub tasks: Vec<AnyTask>,
}

impl Extension {
  #[must_use]
  pub fn named(name: impl Into<String>) -> Self {
    Self {
      name: name.into(),
      ..Self::default()
    }
  }
}
