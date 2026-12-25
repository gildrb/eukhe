use eukhe_ai::api::simple_options::maps_forced_tool_choice;
use eukhe_ai::quirks::Quirks;
use eukhe_ai::types::{Model, ThinkingLevel};
use serde::{Deserialize, Serialize};

use crate::harness::types::ForcedTool;

/// The forced call of one request: the option and its escalation on the
/// request's model. A poll pins it with the request it polls for.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Forcing {
  pub(crate) forced: ForcedTool,
  pub(crate) escalation: ForceEscalation,
}

/// The escalation of one forced call: its retries and what the provider
/// offers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ForceEscalation {
  /// Requests after the first that may still make the call.
  pub(crate) retries: u32,
  /// The provider has a native forced tool choice (model `sup`).
  pub(crate) native: bool,
  /// Setting it costs no prompt-cache invalidation (model `free`).
  pub(crate) free: bool,
}

/// Why a forced call failed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, thiserror::Error)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum ForcedToolError {
  /// No reply of the `attempts` requests called `tool`.
  #[error("The model did not call the forced tool {tool} in {attempts} requests")]
  NotCalled { tool: String, attempts: u32 },
}

impl Forcing {
  /// The forced call `forced` on `model` for a request with `reasoning`:
  /// native support where the request's wire form sends a native forced
  /// choice ([`maps_forced_tool_choice`]: not under Anthropic's manual
  /// extended thinking, for one) and the quirks rulebook does not deny it;
  /// a cost the rulebook does not know counts as not free.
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

/// The instruction every request of a forced call ends with, as a user
/// message.
pub(crate) fn soft_prompt(tool: &str) -> String {
  format!("Call the `{tool}` tool now: your reply must include a call to `{tool}`.")
}

#[cfg(test)]
#[path = "force_tests.rs"]
mod tests;
