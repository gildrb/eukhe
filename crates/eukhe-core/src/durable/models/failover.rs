//! Provider retry timing. The resolver orders candidates; the compiled
//! retry rule selects the next provider and delay.

use eukhe_bend::rules::retry::{self as rules, Policy, Switch, Tried};
use eukhe_bend::{expect_core, Entry};
use eukhe_types::pi_ai::Model;

/// The provider-failover policy (settings `retry.failover`): whether a
/// provider outage may re-route to a sibling provider serving the same
/// model, how many switches one request may make, and the backoff of a
/// return to a provider the request already left.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProviderFailoverPolicy {
    pub enabled: bool,
    /// Switches per request (`retry.failover.maxRetries`).
    pub max_switches: u32,
    /// The wait before the first return to a provider; it doubles each
    /// return (`retry.failover.baseDelayMs`). A return never goes out at
    /// once: with `0` it waits only for a server's wait, else not at all.
    pub base_delay_ms: u64,
    /// The longest wait before a return (`retry.failover.maxDelayMs`): a
    /// provider whose server asks for longer is not returned to.
    pub max_delay_ms: u64,
}

/// The next attempt of a request whose chain holds `len` providers (the
/// primary at 0, then its failover candidates), after the failed attempts
/// `tried` (oldest first; the last one just failed). While a provider of
/// the chain was not tried, the next such one in chain order after the
/// last, at once. Once every one was tried, the next one in chain order
/// after the last whose return wait is positive and at most
/// `max_delay_ms`: the backoff (`base_delay_ms` doubled per earlier return,
/// capped at `max_delay_ms`), and never less than the server's wait of
/// that provider's last failure. Never the provider that just failed;
/// `None` when the switches are spent or no provider may be tried
/// (`bend/retry.bend` `next`; laws `failover_fresh_progress`,
/// `failover_fresh_nearest`, `failover_return_backoff`,
/// `failover_return_progress`, `failover_return_nearest`,
/// `failover_never_twice_in_a_row` and `failover_bounded` of
/// `laws/retry.bend`).
#[must_use]
pub fn next_switch(len: usize, tried: &[Tried], policy: &ProviderFailoverPolicy) -> Option<Switch> {
    let policy = Policy {
        max_switches: policy.max_switches,
        base_delay_ms: policy.base_delay_ms,
        max_delay_ms: policy.max_delay_ms,
    };
    expect_core(Entry::Retry, rules::next_switch(len, tried, policy))
}

/// The `"provider/model-id"` reference of a model (the wire's `backupModel`
/// and `restoredModel` vocabulary).
#[must_use]
pub fn model_reference(model: &Model) -> String {
    format!("{}/{}", model.provider, model.id)
}
