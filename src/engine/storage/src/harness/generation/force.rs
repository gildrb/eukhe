use eukhe_ai::api::simple_options::maps_forced_tool_choice;
use eukhe_ai::quirks::Quirks;
use eukhe_ai::types::{Model, ThinkingLevel};
use serde::{Deserialize, Serialize};

use crate::harness::types::ForcedTool;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Forcing {
  pub(crate) forced: ForcedTool,
  pub(crate) escalation: ForceEscalation,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ForceEscalation {
  pub(crate) retries: u32,
  pub(crate) native: bool,
  pub(crate) free: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, thiserror::Error)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum ForcedToolError {
  #[error("The model did not call the forced tool {tool} in {attempts} requests")]
  NotCalled { tool: String, attempts: u32 },
}

impl Forcing {
  pub(crate) fn of(forced: ForcedTool, model: &Model, reasoning: Option<ThinkingLevel>) -> Self {
    let quirks = Quirks::of(model);
    let escalation = ForceEscalation {
      retries: forced.retries,
      native: maps_forced_tool_choice(model, reasoning)
        && quirks.tool_choice_native() != Some(false),
      free: quirks.tool_choice_free().unwrap_or(false),
    };
    Self { forced, escalation }
  }
}

pub(crate) fn soft_prompt(tool: &str) -> String {
  format!("Call the `{tool}` tool now: your reply must include a call to `{tool}`.")
}

#[cfg(test)]
#[path = "force_tests.rs"]
mod tests;
