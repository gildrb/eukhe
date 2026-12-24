use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
  tag = "kind",
  rename_all = "camelCase",
  rename_all_fields = "camelCase"
)]
pub enum CheckSpec {
  Command {
    command: String,
    #[serde(default)]
    expect: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    timeout_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    protect: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    strength: Option<u32>,
  },
  Judge {
    condition: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    evidence: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    model: Option<String>,
  },
  Until {
    command: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    timeout_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    strength: Option<u32>,
  },
  Intent {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    model: Option<String>,
  },
}

impl CheckSpec {
  #[must_use]
  pub fn intent() -> Self {
    Self::Intent { model: None }
  }

  #[must_use]
  pub fn bar(&self) -> StrengthBar {
    match self {
      Self::Command { strength, .. } | Self::Until { strength, .. } => {
        match strength.unwrap_or(DEFAULT_STRENGTH) {
          0 => StrengthBar::Waived,
          pct => StrengthBar::Needs(pct),
        }
      }
      Self::Judge { .. } | Self::Intent { .. } => StrengthBar::Exempt,
    }
  }
}

pub const DEFAULT_STRENGTH: u32 = 80;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StrengthBar {
  Exempt,
  Waived,
  Needs(u32),
}

#[must_use]
pub fn owner_checks(explicit: Vec<CheckSpec>, intent: bool) -> Vec<CheckSpec> {
  let mut checks = explicit;
  if intent
    && !checks
      .iter()
      .any(|check| matches!(check, CheckSpec::Intent { .. }))
  {
    checks.push(CheckSpec::intent());
  }
  checks
}

crate::pi_ai::string_enum! {
    pub enum CheckVerdict {
        Confirmed => "confirmed",
        Refuted => "refuted",
        Broken => "broken",
        Unjudged => "unjudged",
    }
}

crate::pi_ai::string_enum! {
    pub enum AcceptanceLabel {
        Verified => "verified",
        Failed => "failed",
        Unverified => "unverified",
        ChecksPassedUnconfined => "checks_passed_unconfined",
        ChecksPassedNotCertified => "checks_passed_not_certified",
    }
}

impl AcceptanceLabel {
  #[must_use]
  pub fn text(self) -> &'static str {
    match self {
      Self::Verified => "verified",
      Self::Failed => "failed",
      Self::Unverified => "unverified",
      Self::ChecksPassedUnconfined => "checks passed, unconfined",
      Self::ChecksPassedNotCertified => "checks passed, not certified",
    }
  }

  #[must_use]
  pub fn passed(self) -> bool {
    matches!(self, Self::Verified | Self::ChecksPassedUnconfined)
  }
}

#[cfg(test)]
mod tests {
  use super::{AcceptanceLabel, CheckVerdict};

  #[test]
  fn verdict_and_label_wire_words_are_pinned() {
    for (verdict, word) in [
      (CheckVerdict::Confirmed, "confirmed"),
      (CheckVerdict::Refuted, "refuted"),
      (CheckVerdict::Broken, "broken"),
      (CheckVerdict::Unjudged, "unjudged"),
    ] {
      assert_eq!(verdict.as_str(), word);
      assert_eq!(CheckVerdict::parse(word), Some(verdict));
    }
    for (label, word) in [
      (AcceptanceLabel::Verified, "verified"),
      (AcceptanceLabel::Failed, "failed"),
      (AcceptanceLabel::Unverified, "unverified"),
      (
        AcceptanceLabel::ChecksPassedUnconfined,
        "checks_passed_unconfined",
      ),
      (
        AcceptanceLabel::ChecksPassedNotCertified,
        "checks_passed_not_certified",
      ),
    ] {
      assert_eq!(label.as_str(), word);
      assert_eq!(AcceptanceLabel::parse(word), Some(label));
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AttackOutcome {
  Survived,
  Fails,
  Clean,
  Unrun,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AttackMark {
  pub outcome: AttackOutcome,
  pub at: u64,
  #[serde(default, skip_serializing_if = "String::is_empty")]
  pub path: String,
  #[serde(default, skip_serializing_if = "String::is_empty")]
  pub witness: String,
  #[serde(default, skip_serializing_if = "String::is_empty")]
  pub required: String,
  #[serde(default, skip_serializing_if = "String::is_empty")]
  pub got: String,
  pub note: String,
  pub attacked_at: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Survivor {
  pub path: String,
  pub line: u32,
  pub change: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StrengthMark {
  pub caught: u64,
  pub ran: u64,
  pub planned: u64,
  pub at: u64,
  #[serde(default, skip_serializing_if = "Vec::is_empty")]
  pub survivors: Vec<Survivor>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub note: Option<String>,
  pub measured_at: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProtectedFile {
  pub path: String,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub sha256: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CheckResult {
  pub verdict: CheckVerdict,
  pub at: u64,
  pub summary: String,
  pub evidence: String,
  pub judged_at: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AcceptanceCheck {
  pub spec: CheckSpec,
  #[serde(default, skip_serializing_if = "Vec::is_empty")]
  pub protected: Vec<ProtectedFile>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub result: Option<CheckResult>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub strength: Option<StrengthMark>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AcceptanceEnd {
  pub label: AcceptanceLabel,
  pub at: u64,
  pub ended_at: u64,
  #[serde(default)]
  pub returns: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AcceptanceState {
  pub label: AcceptanceLabel,
  pub state: u64,
  pub revision: u64,
  pub checks: Vec<AcceptanceCheck>,
  pub claimed: bool,
  pub tries: u64,
  pub max_returns: u64,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub last_end: Option<AcceptanceEnd>,
  #[serde(default, skip_serializing_if = "Vec::is_empty")]
  pub attacks: Vec<AttackMark>,
}

impl Default for AcceptanceState {
  fn default() -> Self {
    Self {
      label: AcceptanceLabel::Unverified,
      state: 0,
      revision: 0,
      checks: Vec::new(),
      claimed: false,
      tries: 0,
      max_returns: DEFAULT_MAX_RETURNS,
      last_end: None,
      attacks: Vec::new(),
    }
  }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AcceptanceSeed {
  #[serde(default)]
  pub checks: Vec<CheckSpec>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub max_returns: Option<u64>,
  #[serde(default = "yes", skip_serializing_if = "is_yes")]
  pub intent: bool,
}

impl AcceptanceSeed {
  #[must_use]
  pub fn specs(&self) -> Vec<CheckSpec> {
    owner_checks(self.checks.clone(), self.intent)
  }
}

fn yes() -> bool {
  true
}

#[allow(clippy::trivially_copy_pass_by_ref)]
fn is_yes(value: &bool) -> bool {
  *value
}

pub const DEFAULT_MAX_RETURNS: u64 = 3;
