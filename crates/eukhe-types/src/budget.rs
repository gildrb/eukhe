use serde::{Deserialize, Serialize};

use crate::quota::QuotaWindow;

pub const BUDGET_AMOUNT_MAX: u64 = 9_999_999_999_999;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BudgetDimension {
  Cost,
  Tokens,
  Time,
  ToolCalls,
  Requests,
}

impl BudgetDimension {
  pub const ALL: [BudgetDimension; 5] = [
    BudgetDimension::Cost,
    BudgetDimension::Tokens,
    BudgetDimension::Time,
    BudgetDimension::ToolCalls,
    BudgetDimension::Requests,
  ];

  #[must_use]
  pub fn label(self) -> &'static str {
    match self {
      BudgetDimension::Cost => "cost",
      BudgetDimension::Tokens => "tokens",
      BudgetDimension::Time => "time",
      BudgetDimension::ToolCalls => "tool calls",
      BudgetDimension::Requests => "requests",
    }
  }
}

macro_rules! dimension_field {
    ($dimension:expr, $($borrow:tt)+) => {
        match $dimension {
            BudgetDimension::Cost => $($borrow)+.cost_micros,
            BudgetDimension::Tokens => $($borrow)+.tokens,
            BudgetDimension::Time => $($borrow)+.time_ms,
            BudgetDimension::ToolCalls => $($borrow)+.tool_calls,
            BudgetDimension::Requests => $($borrow)+.requests,
        }
    };
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct BudgetAmounts {
  pub cost_micros: u64,
  pub tokens: u64,
  pub time_ms: u64,
  pub tool_calls: u64,
  pub requests: u64,
}

impl BudgetAmounts {
  #[must_use]
  pub fn get(&self, dimension: BudgetDimension) -> u64 {
    *dimension_field!(dimension, &self)
  }

  #[must_use]
  pub fn with(mut self, dimension: BudgetDimension, value: u64) -> Self {
    *dimension_field!(dimension, &mut self) = value;
    self
  }

  #[must_use]
  pub fn is_zero(&self) -> bool {
    *self == BudgetAmounts::default()
  }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct BudgetLimits {
  #[serde(skip_serializing_if = "Option::is_none")]
  pub cost_micros: Option<u64>,
  #[serde(skip_serializing_if = "Option::is_none")]
  pub tokens: Option<u64>,
  #[serde(skip_serializing_if = "Option::is_none")]
  pub time_ms: Option<u64>,
  #[serde(skip_serializing_if = "Option::is_none")]
  pub tool_calls: Option<u64>,
  #[serde(skip_serializing_if = "Option::is_none")]
  pub requests: Option<u64>,
}

impl BudgetLimits {
  #[must_use]
  pub fn get(&self, dimension: BudgetDimension) -> Option<u64> {
    *dimension_field!(dimension, &self)
  }

  #[must_use]
  pub fn with(mut self, dimension: BudgetDimension, value: Option<u64>) -> Self {
    *dimension_field!(dimension, &mut self) = value;
    self
  }

  #[must_use]
  pub fn is_unlimited(&self) -> bool {
    *self == BudgetLimits::default()
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BudgetLimitsMode {
  Off,
  On,
}

impl BudgetLimitsMode {
  #[must_use]
  pub fn word(self) -> &'static str {
    match self {
      BudgetLimitsMode::Off => "off",
      BudgetLimitsMode::On => "on",
    }
  }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunKind {
  #[default]
  Interactive = 0,
  Headless = 1,
  Sdk = 2,
  Scheduled = 3,
  Loop = 4,
  Autoresearch = 5,
}

impl RunKind {
  pub const ALL: [RunKind; 6] = [
    RunKind::Interactive,
    RunKind::Headless,
    RunKind::Sdk,
    RunKind::Scheduled,
    RunKind::Loop,
    RunKind::Autoresearch,
  ];

  #[must_use]
  pub fn slug(self) -> &'static str {
    match self {
      RunKind::Interactive => "interactive",
      RunKind::Headless => "headless",
      RunKind::Sdk => "sdk",
      RunKind::Scheduled => "scheduled",
      RunKind::Loop => "loop",
      RunKind::Autoresearch => "autoresearch",
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AuthClass {
  Plan = 0,
  ApiKey = 1,
  Local = 2,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LimitValue {
  At(u64),
  Unlimited,
}

impl LimitValue {
  pub const UNLIMITED: &'static str = "unlimited";

  #[must_use]
  pub fn at(self) -> Option<u64> {
    match self {
      LimitValue::At(value) => Some(value),
      LimitValue::Unlimited => None,
    }
  }
}

impl Serialize for LimitValue {
  fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
    match self {
      LimitValue::At(value) => serializer.serialize_u64(*value),
      LimitValue::Unlimited => serializer.serialize_str(Self::UNLIMITED),
    }
  }
}

impl<'de> Deserialize<'de> for LimitValue {
  fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Wire {
      At(u64),
      Word(String),
    }
    match Wire::deserialize(deserializer)? {
      Wire::At(value) => Ok(LimitValue::At(value)),
      Wire::Word(word) if word == Self::UNLIMITED => Ok(LimitValue::Unlimited),
      Wire::Word(word) => Err(serde::de::Error::custom(format!(
        "a limit is a number or \"{}\", not \"{word}\"",
        Self::UNLIMITED
      ))),
    }
  }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct RunLimits {
  #[serde(skip_serializing_if = "Option::is_none")]
  pub cost_micros: Option<LimitValue>,
  #[serde(skip_serializing_if = "Option::is_none")]
  pub tokens: Option<LimitValue>,
  #[serde(skip_serializing_if = "Option::is_none")]
  pub time_ms: Option<LimitValue>,
  #[serde(skip_serializing_if = "Option::is_none")]
  pub tool_calls: Option<LimitValue>,
  #[serde(skip_serializing_if = "Option::is_none")]
  pub requests: Option<LimitValue>,
}

impl RunLimits {
  #[must_use]
  pub fn get(&self, dimension: BudgetDimension) -> Option<LimitValue> {
    *dimension_field!(dimension, &self)
  }

  #[must_use]
  pub fn with(mut self, dimension: BudgetDimension, value: Option<LimitValue>) -> Self {
    *dimension_field!(dimension, &mut self) = value;
    self
  }

  #[must_use]
  pub fn is_unset(&self) -> bool {
    *self == RunLimits::default()
  }

  #[must_use]
  pub fn over(self, under: RunLimits) -> RunLimits {
    BudgetDimension::ALL
      .into_iter()
      .fold(self, |layer, dimension| match layer.get(dimension) {
        Some(_) => layer,
        None => layer.with(dimension, under.get(dimension)),
      })
  }

  #[must_use]
  pub fn counted(&self) -> BudgetLimits {
    BudgetDimension::ALL
      .into_iter()
      .fold(BudgetLimits::default(), |limits, dimension| {
        limits.with(dimension, self.get(dimension).and_then(LimitValue::at))
      })
  }
}

impl From<BudgetLimits> for RunLimits {
  fn from(limits: BudgetLimits) -> Self {
    BudgetDimension::ALL
      .into_iter()
      .fold(RunLimits::default(), |layer, dimension| {
        layer.with(dimension, limits.get(dimension).map(LimitValue::At))
      })
  }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "source", content = "name")]
pub enum LimitSource {
  #[default]
  UntilFinished,
  Set,
  LimitsProfile,
  Profile,
  Preset(String),
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct BudgetSources {
  pub cost_micros: LimitSource,
  pub tokens: LimitSource,
  pub time_ms: LimitSource,
  pub tool_calls: LimitSource,
  pub requests: LimitSource,
}

impl BudgetSources {
  #[must_use]
  pub fn get(&self, dimension: BudgetDimension) -> &LimitSource {
    dimension_field!(dimension, &self)
  }

  #[must_use]
  pub fn with(mut self, dimension: BudgetDimension, source: LimitSource) -> Self {
    *dimension_field!(dimension, &mut self) = source;
    self
  }

  #[must_use]
  pub fn until_finished(&self) -> bool {
    *self == BudgetSources::default()
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BudgetUse {
  Work = 0,
  Final = 1,
  Side = 2,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "why", content = "dimension")]
pub enum BudgetRefusal {
  Short(BudgetDimension),
  Held,
  Stopped,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BudgetPhase {
  #[default]
  Working,
  WrapUp,
  Exhausted,
}

impl BudgetPhase {
  #[must_use]
  pub fn slug(self) -> &'static str {
    match self {
      BudgetPhase::Working => "working",
      BudgetPhase::WrapUp => "wrap_up",
      BudgetPhase::Exhausted => "exhausted",
    }
  }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct BudgetReport {
  pub session_id: String,
  pub agent_session_id: String,
  pub limits: BudgetLimits,
  pub free: BudgetAmounts,
  pub held: BudgetAmounts,
  pub spent: BudgetAmounts,
  pub lent: BudgetAmounts,
  pub over: BudgetAmounts,
  pub phase: BudgetPhase,
  #[serde(skip_serializing_if = "Option::is_none")]
  pub short: Option<BudgetDimension>,
  #[serde(skip_serializing_if = "Option::is_none")]
  pub deadline_ms: Option<u64>,
  #[serde(skip_serializing_if = "Option::is_none")]
  pub parent_session_id: Option<String>,
  #[serde(skip_serializing_if = "Option::is_none")]
  pub kind: Option<RunKind>,
  #[serde(skip_serializing_if = "BudgetSources::until_finished")]
  pub sources: BudgetSources,
  #[serde(skip_serializing_if = "is_zero")]
  pub program_runs: u64,
  #[serde(skip_serializing_if = "Option::is_none")]
  pub plan: Option<PlanShare>,
  #[serde(skip_serializing_if = "Option::is_none")]
  pub next: Option<NextRun>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct NextRun {
  #[serde(skip_serializing_if = "RunLimits::is_unset")]
  pub limits: RunLimits,
  #[serde(skip_serializing_if = "BudgetAmounts::is_zero")]
  pub added: BudgetAmounts,
}

impl NextRun {
  #[must_use]
  pub fn is_empty(&self) -> bool {
    *self == NextRun::default()
  }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct PlanShare {
  pub reserve_percent: u64,
  pub windows: Vec<QuotaWindow>,
  pub wrapped_by: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlanNotice {
  pub provider: String,
  pub window: QuotaWindow,
  pub reserve_percent: u64,
}

#[allow(clippy::trivially_copy_pass_by_ref)] // serde's `skip_serializing_if` passes a reference.
fn is_zero(count: &u64) -> bool {
  *count == 0
}

#[must_use]
pub fn dollars(micros: u64) -> String {
  if (1..5_000).contains(&micros) {
    return format!("$0.{:04}", micros.div_ceil(100));
  }
  let cents = micros.saturating_add(5_000) / 10_000;
  format!("${}.{:02}", cents / 100, cents % 100)
}

#[must_use]
pub fn grouped_count(value: u64) -> String {
  let digits = value.to_string();
  let mut grouped = String::with_capacity(digits.len() + digits.len() / 3);
  for (place, digit) in digits.chars().enumerate() {
    if place > 0 && (digits.len() - place).is_multiple_of(3) {
      grouped.push(',');
    }
    grouped.push(digit);
  }
  grouped
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn a_limit_is_a_number_or_unlimited_on_the_wire_and_unlimited_is_not_counted() {
    let asked = RunLimits {
      cost_micros: Some(LimitValue::Unlimited),
      requests: Some(LimitValue::At(3)),
      ..RunLimits::default()
    };
    let wire = serde_json::json!({"costMicros": "unlimited", "requests": 3});
    assert_eq!(serde_json::to_value(asked).unwrap(), wire);
    assert_eq!(serde_json::from_value::<RunLimits>(wire).unwrap(), asked);
    assert!(serde_json::from_value::<RunLimits>(serde_json::json!({"tokens": "lots"})).is_err());
    assert_eq!(
      asked.counted(),
      BudgetLimits {
        requests: Some(3),
        ..BudgetLimits::default()
      }
    );
  }

  #[test]
  fn a_report_of_a_run_names_its_kind_sources_and_programs_on_the_wire() {
    let report = BudgetReport {
      kind: Some(RunKind::Loop),
      sources: BudgetSources {
        cost_micros: LimitSource::Preset("deep".to_owned()),
        requests: LimitSource::Set,
        ..BudgetSources::default()
      },
      program_runs: 2,
      ..BudgetReport::default()
    };
    let wire = serde_json::to_value(&report).unwrap();
    assert_eq!(
      (
        &wire["kind"],
        &wire["sources"]["costMicros"],
        &wire["sources"]["tokens"],
        &wire["programRuns"]
      ),
      (
        &serde_json::json!("loop"),
        &serde_json::json!({"source": "preset", "name": "deep"}),
        &serde_json::json!({"source": "until_finished"}),
        &serde_json::json!(2),
      )
    );
    assert_eq!(
      serde_json::from_value::<BudgetReport>(wire).unwrap(),
      report
    );
  }
}
