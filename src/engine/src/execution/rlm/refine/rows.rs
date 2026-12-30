use serde_json::{json, Value};

use super::super::CustomNotice;
use crate::orchestration::refinement::executor::AutoRefineReview;
use crate::orchestration::refinement::{
  format_refinement_notice_body, HarnessScope, RefinementResult,
};
use crate::session::context::messages::{
  REFINEMENT_NOTICE_CUSTOM_TYPE, REFINEMENT_OUTCOME_CUSTOM_TYPE,
};

pub const AUTO_REFINE_COMPACT_REASON: &str = "compact";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AutoRefineGates {
  pub enabled: bool,
  pub turn_interval: u64,
  pub compact: bool,
  pub cooldown_ms: u64,
}

impl Default for AutoRefineGates {
  fn default() -> Self {
    Self {
      enabled: true,
      turn_interval: 25,
      compact: true,
      cooldown_ms: 20 * 60 * 1000,
    }
  }
}

impl AutoRefineGates {
  #[must_use]
  pub fn from_settings(raw: Option<&crate::resources::settings::AutoRefineSettings>) -> Self {
    let Some(raw) = raw else {
      return Self::default();
    };
    let defaults = Self::default();
    Self {
      enabled: raw.enabled.unwrap_or(defaults.enabled),
      turn_interval: raw.turn_interval.unwrap_or(defaults.turn_interval).max(1),
      compact: raw.compact.unwrap_or(defaults.compact),
      cooldown_ms: raw.cooldown_ms.unwrap_or(defaults.cooldown_ms),
    }
  }
}

#[must_use]
pub fn auto_refine_instructions(reason: &str, review: &AutoRefineReview) -> String {
  let detail = review
    .instructions
    .as_deref()
    .map_or_default(|instructions| {
      format!(
        "

Reviewer instructions: {instructions}"
      )
    });
  format!(
        "Automatic refine review triggered by {reason}. Only create/update/delete local harness entries if there is clear evidence that should help this session continue. Prefer an empty edits array over speculative or one-off memories. Do not promote anything global unless explicitly requested. Reviewer rationale: {}{detail}",
        review.rationale
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RefinementSource {
  Auto,
  User,
  SelfRefine,
}

const SOURCE_NAMES: [&str; 3] = ["auto", "user", "self"];

impl RefinementSource {
  fn as_str(self) -> &'static str {
    SOURCE_NAMES[self as usize]
  }
}

fn details(result: &RefinementResult, source: Option<RefinementSource>) -> Value {
  let mut details = json!({
      "refinementId": result.id,
      "summary": result.summary,
      "scope": result.scope.unwrap_or(HarnessScope::Local),
      "edits": result.applied_edits,
  });
  if let Some(source) = source {
    details["source"] = json!(source.as_str());
  }
  if let Some(rollback) = &result.rollback_of {
    details["rollbackOf"] = json!(rollback);
  }
  details
}

#[must_use]
pub(super) fn create_refinement_outcome_message(result: &RefinementResult) -> CustomNotice {
  let details = details(result, None);
  CustomNotice::new(
    REFINEMENT_OUTCOME_CUSTOM_TYPE,
    format!("Refinement complete: {}", result.summary),
    true,
    Some(details),
  )
}

#[must_use]
pub(super) fn create_refinement_notice_message(
  result: &RefinementResult,
  source: RefinementSource,
) -> CustomNotice {
  let details = details(result, Some(source));
  CustomNotice::new(
    REFINEMENT_NOTICE_CUSTOM_TYPE,
    format!(
      "[{}-refinement]\n\n{}",
      source.as_str(),
      format_refinement_notice_body(result)
    ),
    false,
    Some(details),
  )
}

#[cfg(test)]
#[path = "rows_tests.rs"]
mod tests;
