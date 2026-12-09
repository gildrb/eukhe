//! Provider failover on the durable path: the failover policy, the
//! candidate chain (the TS backup-model retry, `_handleBackupModelRetry`,
//! over the pi-ai catalog) and the walk over it ([`next_switch`]).
//!
//! The durable Harness already owns the per-provider quick retries (its
//! durable attempt loop with backoff).
//! What it cannot do is move a turn to a sibling provider: when a whole
//! provider is down, every retry hits the same outage and the turn dies.
//! The provider runtime (see [`super::provider`]) wraps the provider stream
//! functions and adds exactly that move: after a retryable provider
//! failure, the request re-routes to the next configured provider serving
//! the same model id. One request visits every provider of its chain once,
//! at once; it returns to a provider it left only after the failover
//! backoff and the server's wait of that provider's failure. The walk runs
//! as the compiled Bend model `bend/retry.bend` (`eukhe_bend::rules::retry`);
//! `laws/retry.bend` states its laws.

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

/// Provider-failover candidates for `current`: the other auth-configured
/// providers serving the same model id, in catalog order starting after
/// `current`'s provider, one per provider, over the pi-ai catalog.
///
/// Rotation keeps the chain stable for every starting provider: with
/// catalog order A, B, C the candidates for B are C then A.
#[must_use]
pub fn failover_candidates(current: &Model, available: &[Model]) -> Vec<Model> {
    // Same model id, other providers: first catalog entry wins per provider.
    let mut candidates: Vec<&Model> = Vec::new();
    for model in available
        .iter()
        .filter(|model| model.id == current.id && model.provider != current.provider)
    {
        if !candidates
            .iter()
            .any(|candidate| candidate.provider == model.provider)
        {
            candidates.push(model);
        }
    }
    // Rotate so the provider after `current` (by catalog position) leads:
    // with catalog order A, B, C the candidates for B are C then A.
    let current_position = available
        .iter()
        .position(|model| model.provider == current.provider);
    if let Some(position) = current_position {
        candidates.sort_by_key(|candidate| {
            let candidate_position = available
                .iter()
                .position(|model| model.provider == candidate.provider)
                .unwrap_or(usize::MAX);
            if candidate_position > position {
                candidate_position
            } else {
                candidate_position + available.len()
            }
        });
    }
    candidates.into_iter().cloned().collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use eukhe_types::pi_ai::{Api, Modality, ModelCost, ProviderId};

    fn catalog_model(provider: &str, id: &str) -> Model {
        Model {
            id: id.into(),
            name: format!("{provider} {id}").into(),
            api: Api::parse("faux"),
            provider: ProviderId::parse(provider),
            base_url: String::new(),
            input: vec![Modality::Text],
            input_limits: None,
            cost: ModelCost::default(),
            headers: None,
            model_type: None,
            reasoning: false,
            thinking_level_map: None,
            prompt_cache: None,
            context_window: 100_000,
            max_tokens: 4_096,
            sampling_params: None,
            sampling_params_by_thinking_level: None,
            compat: None,
            featured: None,
        }
    }

    fn catalog() -> Vec<Model> {
        vec![
            catalog_model("alpha", "shared-1"),
            catalog_model("beta", "shared-1"),
            catalog_model("gamma", "shared-1"),
            catalog_model("beta", "other-model"),
        ]
    }

    #[test]
    fn orders_candidates_by_catalog_after_the_current_provider() {
        let candidates = failover_candidates(&catalog_model("beta", "shared-1"), &catalog());
        assert_eq!(
            candidates
                .iter()
                .map(|model| model.provider.as_str())
                .collect::<Vec<_>>(),
            ["gamma", "alpha"]
        );
    }

    #[test]
    fn keeps_one_candidate_per_provider_and_only_the_same_model_id() {
        let candidates = failover_candidates(&catalog_model("alpha", "shared-1"), &catalog());
        assert_eq!(
            candidates
                .iter()
                .map(|model| (model.provider.as_str(), model.id.as_ref()))
                .collect::<Vec<_>>(),
            [("beta", "shared-1"), ("gamma", "shared-1")]
        );
        assert_eq!(
            failover_candidates(&catalog_model("beta", "other-model"), &catalog()).len(),
            0
        );
    }

    #[test]
    fn the_model_reference_is_the_wire_vocabulary() {
        assert_eq!(
            model_reference(&catalog_model("local-inference", "glm-5.3")),
            "local-inference/glm-5.3"
        );
    }
}
