mod common;

use common::assert_match_object;
use eukhe_ai::env_api_keys::find_env_keys;
use eukhe_ai::providers::all::get_builtin_models;
use eukhe_types::pi_ai::{Model, ProviderEnv};
use serde_json::json;

const QWEN_REASONING_EFFORT_MODELS: [&str; 5] = [
    "deepseek-v4-flash",
    "deepseek-v4-pro",
    "glm-5",
    "glm-5.1",
    "glm-5.2",
];
const QWEN38_MODELS: [&str; 2] = ["qwen3.8-flash", "qwen3.8-max"];

fn qwen_reasoning_effort_model_cases() -> Vec<(&'static str, &'static str)> {
    let mut cases: Vec<(&str, &str)> = ["qwen-token-plan", "qwen-token-plan-cn"]
        .into_iter()
        .flat_map(|provider| {
            QWEN_REASONING_EFFORT_MODELS
                .into_iter()
                .map(move |model_id| (provider, model_id))
        })
        .collect();
    cases.extend(
        [
            "deepseek-v4-flash-0731",
            "deepseek-v4-pro",
            "deepseek-v4-pro-0813",
            "glm-5.2",
        ]
        .into_iter()
        .map(|model_id| ("qwen-token-plan-individual", model_id)),
    );
    cases
}

fn qwen38_model_cases() -> Vec<(&'static str, &'static str)> {
    [
        "qwen-token-plan",
        "qwen-token-plan-cn",
        "qwen-token-plan-individual",
    ]
    .into_iter()
    .flat_map(|provider| {
        QWEN38_MODELS
            .into_iter()
            .map(move |model_id| (provider, model_id))
    })
    .collect()
}

fn find(provider: &str, model_id: &str) -> Model {
    get_builtin_models(provider)
        .into_iter()
        .find(|candidate| candidate.id.as_ref() == model_id)
        .unwrap_or_else(|| panic!("Missing model: {provider}/{model_id}"))
}

#[test]
fn reuses_the_international_token_plan_environment_variable() {
    let env = ProviderEnv::from([("QWEN_TOKEN_PLAN_API_KEY".to_owned(), "test".to_owned())]);
    assert_eq!(
        find_env_keys("qwen-token-plan-individual", Some(&env)),
        Some(vec!["QWEN_TOKEN_PLAN_API_KEY".to_owned()])
    );
}

#[test]
fn exposes_qwen_reasoning_effort_levels_for_each_provider_model() {
    for (provider, model_id) in qwen_reasoning_effort_model_cases() {
        let model = find(provider, model_id);
        assert_match_object(
            &model.thinking_level_map,
            &json!({
                "minimal": null,
                "low": null,
                "medium": null,
                "high": "high",
                "xhigh": null,
                "max": "max",
            }),
        );
    }
}

#[test]
fn exposes_qwen3_8_reasoning_effort_levels_for_each_provider_model() {
    for (provider, model_id) in qwen38_model_cases() {
        let model = find(provider, model_id);
        assert_match_object(
            &model.thinking_level_map,
            &json!({
                "minimal": null,
                "low": "low",
                "medium": "medium",
                "high": null,
                "xhigh": "xhigh",
                "max": null,
            }),
        );
    }
}
