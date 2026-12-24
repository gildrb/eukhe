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
mod tests {
  use eukhe_ai::types::{Model, ThinkingLevel};
  use serde_json::json;

  use super::{ForceEscalation, Forcing};
  use crate::harness::types::ForcedTool;

  #[test]
  fn manual_extended_thinking_has_no_native_forced_choice() {
    let model: Model = serde_json::from_value(json!({
        "id": "claude-sonnet-4-5",
        "name": "Claude Sonnet 4.5",
        "api": "anthropic-messages",
        "provider": "anthropic",
        "baseUrl": "https://api.anthropic.com",
        "reasoning": true,
        "input": ["text"],
        "cost": { "input": 0, "output": 0, "cacheRead": 0, "cacheWrite": 0 },
        "contextWindow": 200_000,
        "maxTokens": 64_000,
    }))
    .unwrap();
    let forced = ForcedTool {
      tool: "lookup".to_owned(),
      retries: 2,
    };
    let without = ForceEscalation {
      retries: 2,
      native: false,
      free: false,
    };
    assert_eq!(
      (
        Forcing::of(forced.clone(), &model, Some(ThinkingLevel::High)),
        Forcing::of(forced.clone(), &model, None),
      ),
      (
        Forcing {
          forced: forced.clone(),
          escalation: without,
        },
        Forcing {
          forced,
          escalation: ForceEscalation {
            native: true,
            ..without
          },
        },
      )
    );
  }

  #[test]
  fn opus_5_5_has_no_native_forced_choice() {
    let model = eukhe_ai::providers::all::get_builtin_model("anthropic", "claude-opus-5-5")
      .expect("built-in Opus 5.5");
    let forced = ForcedTool {
      tool: "lookup".to_owned(),
      retries: 2,
    };
    assert!(
      !Forcing::of(forced, &model, Some(ThinkingLevel::High))
        .escalation
        .native
    );
  }
}
