use std::sync::Arc;

use super::extension::{Extension, PromptSection};
use super::tools::ToolRegistration;
pub use crate::harness::registry::RegistrySnapshot;
use crate::session::Unsubscribe;
use crate::tasks::AnyTask;

#[derive(Debug, Clone)]
pub struct InstalledTool {
  pub extension: Arc<Extension>,
  pub tool: Arc<ToolRegistration>,
}

#[derive(Debug, Clone)]
pub struct InstalledSection {
  pub extension: Arc<Extension>,
  pub section: Arc<PromptSection>,
}

#[derive(Debug, Clone)]
pub(crate) struct BuiltinTasks {
  pub(crate) generation: AnyTask,
  pub(crate) tool: AnyTask,
  pub(crate) compaction: AnyTask,
}

impl BuiltinTasks {
  pub(crate) fn new() -> Self {
    Self {
      generation: crate::harness::generation::GENERATION_TASK.erase(),
      tool: crate::harness::tool::TOOL_TASK.erase(),
      compaction: crate::harness::compaction::COMPACTION_TASK.erase(),
    }
  }

  pub(crate) fn to_vec(&self) -> Vec<AnyTask> {
    vec![
      self.generation.clone(),
      self.tool.clone(),
      self.compaction.clone(),
    ]
  }
}

pub trait RegistryReader: Send + Sync {
  fn snapshot(&self) -> RegistrySnapshot;
  fn subscribe(&self, listener: Arc<dyn Fn() + Send + Sync>) -> Unsubscribe;
}
