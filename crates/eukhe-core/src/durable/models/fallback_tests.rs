use super::*;
use eukhe_types::pi_ai::{Api, Modality, ModelCost, ProviderId};

fn model(provider: &str, id: &str) -> Model {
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

/// The candidates of the settings `settings` over `available`.
fn candidates(settings: &serde_json::Value, available: &[Model]) -> Vec<String> {
  let dir = tempfile::tempdir().unwrap();
  std::fs::write(dir.path().join("settings.json"), settings.to_string()).unwrap();
  let settings = SettingsManager::create(dir.path(), dir.path());
  configured_models(&settings, available)
    .iter()
    .map(model_reference)
    .collect()
}

/// A model the user configured to do the run's work whose provider has
/// credentials is a candidate: the scope's in its order, then the work
/// roles' (chat, image, subagent, worker, gateway); one without
/// credentials (absent from `available`) never is.
#[test]
fn candidates_are_the_work_models_with_credentials() {
  let available = [
    model("alpha", "a-1"),
    model("alpha", "a-2"),
    model("beta", "b-1"),
    model("beta", "b-2"),
    model("epsilon", "e-1"),
    model("zeta", "z-1"),
  ];
  assert_eq!(
    candidates(
      &serde_json::json!({
          "enabledModels": ["beta/b-1", "gamma/g-1"],
          "defaultProvider": "alpha",
          "defaultModel": "a-1",
          "imageModel": "epsilon/e-1",
          "subagentDefaultModel": "beta/b-2",
          "workerModel": "alpha/a-2",
          "gateway": { "signal": { "model": "zeta/z-1" } },
      }),
      &available
    ),
    [
      "beta/b-1",
      "alpha/a-1",
      "epsilon/e-1",
      "beta/b-2",
      "alpha/a-2",
      "zeta/z-1"
    ]
  );
}

/// A model configured only for a side job (memory, summaries,
/// `rlm.query`) is no candidate, though its provider has credentials;
/// the same model configured for work too keeps its work place.
#[test]
fn a_side_jobs_model_is_a_candidate_only_when_it_also_does_work() {
  let available = [
    model("alpha", "a-1"),
    model("beta", "b-1"),
    model("delta", "d-1"),
    model("memory", "m-1"),
    model("query", "q-1"),
  ];
  assert_eq!(
    candidates(
      &serde_json::json!({
          "enabledModels": ["beta/b-1"],
          "defaultProvider": "alpha",
          "defaultModel": "a-1",
          "memory": { "model": "memory/m-1" },
          "auxiliaryModel": "delta/d-1",
          "rlm": { "queryModel": "query/q-1" },
      }),
      &available
    ),
    ["beta/b-1", "alpha/a-1"]
  );
  assert_eq!(
    candidates(
      &serde_json::json!({
          "enabledModels": ["beta/b-1"],
          "defaultProvider": "alpha",
          "defaultModel": "a-1",
          "memory": { "model": "beta/b-1" },
          "auxiliaryModel": "alpha/a-1",
      }),
      &available
    ),
    ["beta/b-1", "alpha/a-1"]
  );
}

/// The default model of every provider with credentials, in provider
/// id order: another model of a signed-in provider is none, nor is the
/// default of a provider without credentials.
#[test]
fn defaults_are_the_signed_in_providers_default_models() {
  let default = |provider: &str| {
    model(
      provider,
      eukhe_ai::quirks::provider_default_model(provider).unwrap(),
    )
  };
  let available = [
    model("openai-codex", "not-the-default"),
    default("openai-codex"),
    default("anthropic"),
    model("faux", "f-1"),
  ];
  assert_eq!(
    signed_in_defaults(&available),
    [default("anthropic"), default("openai-codex")]
  );
}

/// The core's choice names a model by its place: past the tried ones,
/// the candidates first, then the defaults; an end carries its cause.
#[test]
fn the_step_names_the_first_untried_candidate_then_default() {
  let candidates = [model("p", "a"), model("q", "b"), model("r", "c")];
  let [a, b, c] = &candidates;
  let defaults = [b.clone(), model("s", "d")];
  assert_eq!(
    [
      step(Why::Login, &candidates, &[], &candidates[..1]),
      step(Why::Login, &candidates, &[], &candidates),
      step(Why::Login, &candidates, &defaults, &candidates),
      step(
        Why::Quota { until_ms: 7 },
        &candidates,
        &[],
        &[c.clone(), a.clone(), b.clone()]
      ),
      step(
        Why::Failed {
          failures: 1,
          retries: 3
        },
        &candidates,
        &defaults,
        &candidates[..1]
      ),
    ],
    [
      Step::Switch(1),
      Step::End(Why::Login),
      Step::Switch(4),
      Step::Hold { until_ms: 7 },
      Step::Keep
    ]
  );
}

/// An end on a provider without a usable login names the cause and
/// the command that signs in again; every other end keeps the
/// provider's own failure.
#[test]
fn an_end_on_a_login_names_the_login_command() {
  let from = model("anthropic", "claude-haiku-4-5");
  assert_eq!(
            [
                end_report(Why::Login, &from, "OAuth refresh failed for anthropic: 400"),
                end_report(
                    Why::Failed {
                        failures: 4,
                        retries: 3
                    },
                    &from,
                    "overloaded"
                ),
            ],
            [
                Some(
                    "The run ended: anthropic has no usable login (OAuth refresh failed for anthropic: 400), and no other signed-in provider can take the run. Fix: run eukhe and type /login anthropic"
                        .to_owned()
                ),
                None,
            ]
        );
}
