use std::fmt;
use std::sync::Arc;

use eukhe_types::pi_ai::ModelThinkingLevel;
use serde::{Deserialize, Serialize};

use super::extension::{Extension, PromptSection};
use super::tools::ToolRegistration;
use crate::harness::tool::ToolTaskInput;
use crate::types::{ConversationId, DocumentReader};

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelRef {
  pub provider: String,
  pub model_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ExtensionSelection {
  Exactly(Vec<String>),
  Edit {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    add: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    remove: Option<Vec<String>>,
  },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ToolFilter {
  Exactly(Vec<String>),
  Remove { remove: Vec<String> },
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentState {
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub model: Option<ModelRef>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub thinking_level: Option<ModelThinkingLevel>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub extensions: Option<ExtensionSelection>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub tools: Option<ToolFilter>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub model_tools: Option<ToolFilter>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub instructions: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub cwd: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum FieldChange<T> {
  #[default]
  Keep,
  Clear,
  Set(T),
}

#[derive(Debug, Clone)]
pub enum ExtensionsChange {
  Exactly(Vec<Arc<Extension>>),
  Edit {
    add: Option<Vec<Arc<Extension>>>,
    remove: Option<Vec<Arc<Extension>>>,
  },
}

#[derive(Debug, Clone)]
pub enum ToolsChange {
  Exactly(Vec<Arc<ToolRegistration>>),
  Remove(Vec<Arc<ToolRegistration>>),
}

#[derive(Debug, Clone, Default)]
pub struct AgentChange {
  pub model: FieldChange<ModelRef>,
  pub thinking_level: FieldChange<ModelThinkingLevel>,
  pub extensions: FieldChange<ExtensionsChange>,
  pub tools: FieldChange<ToolsChange>,
  pub model_tools: FieldChange<ToolsChange>,
  pub instructions: FieldChange<String>,
  pub cwd: FieldChange<String>,
}

#[derive(Debug, Clone)]
pub struct Agent {
  pub model: Option<ModelRef>,
  pub thinking_level: ModelThinkingLevel,
  pub extensions: Vec<Arc<Extension>>,
  pub tools: Vec<Arc<ToolRegistration>>,
  pub callable: Vec<Arc<ToolRegistration>>,
  pub sections: Vec<Arc<PromptSection>>,
  pub instructions: Option<String>,
  pub cwd: Option<String>,
}

impl Agent {
  #[must_use]
  pub fn tools_for(&self, input: &ToolTaskInput) -> &[Arc<ToolRegistration>] {
    match input {
      ToolTaskInput::Model { .. } => &self.tools,
      ToolTaskInput::Nested { .. } => &self.callable,
    }
  }
}

#[derive(Clone)]
pub struct EnvTarget {
  pub conversation_id: ConversationId,
  pub cwd: Option<String>,
  pub read: Arc<dyn DocumentReader>,
}

impl fmt::Debug for EnvTarget {
  fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
    formatter
      .debug_struct("EnvTarget")
      .field("conversation_id", &self.conversation_id)
      .field("cwd", &self.cwd)
      .finish_non_exhaustive()
  }
}
