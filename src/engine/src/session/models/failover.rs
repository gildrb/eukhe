use eukhe_bend::rules::retry::{self as rules, Policy, Switch, Tried};
use eukhe_bend::{expect_core, Entry};
use eukhe_types::pi_ai::Model;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProviderFailoverPolicy {
  pub enabled: bool,
  pub max_switches: u32,
  pub base_delay_ms: u64,
  pub max_delay_ms: u64,
}

#[must_use]
pub fn next_switch(len: usize, tried: &[Tried], policy: &ProviderFailoverPolicy) -> Option<Switch> {
  let policy = Policy {
    max_switches: policy.max_switches,
    base_delay_ms: policy.base_delay_ms,
    max_delay_ms: policy.max_delay_ms,
  };
  expect_core(Entry::Retry, rules::next_switch(len, tried, policy))
}

#[must_use]
pub fn model_reference(model: &Model) -> String {
  format!("{}/{}", model.provider, model.id)
}
