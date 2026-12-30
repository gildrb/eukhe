use eukhe_bend::rules::model_facts;
use eukhe_types::pi_ai::Model;

use crate::quirks::Quirks;

#[must_use]
pub fn adaptive_thinking(model: &Model) -> bool {
  let compat = model
    .compat
    .as_ref()
    .and_then(|compat| compat.as_anthropic_messages())
    .and_then(|compat| compat.force_adaptive_thinking);
  model_facts::adaptive(compat, Quirks::of(model).adaptive_thinking())
}
