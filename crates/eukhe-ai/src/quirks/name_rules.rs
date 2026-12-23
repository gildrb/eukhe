use eukhe_bend::rules::model_name::NameRule;
use serde::Deserialize;

/// One rule as the rulebook writes it.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum NameRuleEntry {
  Contains(Vec<String>),
  Is(Vec<String>),
  Starts(Vec<String>),
  Then(String, String),
  Number(NumberEntry),
  SegmentStarts(Vec<String>),
}

/// The `number` rule as the rulebook writes it.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct NumberEntry {
  after: Vec<String>,
  at_least: u8,
  #[serde(default)]
  whole: bool,
}

/// The rules of `entries`; `Err` says why one is not a rule (a `number`
/// whose `at_least` is not a digit from 1 to 9).
pub(super) fn rules(entries: Vec<NameRuleEntry>) -> Result<Vec<NameRule>, String> {
  entries
    .into_iter()
    .map(|entry| match entry {
      NameRuleEntry::Contains(parts) => Ok(NameRule::Contains(parts)),
      NameRuleEntry::Is(names) => Ok(NameRule::Is(names)),
      NameRuleEntry::Starts(heads) => Ok(NameRule::Starts(heads)),
      NameRuleEntry::Then(first, second) => Ok(NameRule::Then(first, second)),
      NameRuleEntry::Number(NumberEntry {
        after,
        at_least,
        whole,
      }) => (1..=9)
        .contains(&at_least)
        .then_some(NameRule::Number {
          after,
          at_least,
          whole,
        })
        .ok_or_else(|| format!("a `number` rule needs `at_least` from 1 to 9, not {at_least}")),
      NameRuleEntry::SegmentStarts(heads) => Ok(NameRule::SegmentStarts(heads)),
    })
    .collect()
}
