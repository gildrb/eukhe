mod common;

use common::assert_match_object;
use eukhe_ai::providers::github_copilot_models::GITHUB_COPILOT_MODELS;
use eukhe_types::pi_ai::Model;

fn copilot(id: &str) -> &'static Model {
    GITHUB_COPILOT_MODELS.get(id).expect("copilot model")
}

// Regression test for https://github.com/earendil-works/pi/issues/9209
#[test]
fn routes_all_github_copilot_gpt_models_through_the_responses_api() {
    let gpt_models: Vec<&Model> = GITHUB_COPILOT_MODELS
        .values()
        .filter(|model| model.id.starts_with("gpt-"))
        .collect();
    assert_ne!(gpt_models, [] as [&eukhe_ai::types::Model; 0]);
    assert!(gpt_models
        .iter()
        .all(|model| model.api.as_str() == "openai-responses"));
    assert_eq!(copilot("gpt-6-astra").api.as_str(), "openai-responses");
    for model_id in ["gpt-6-sol", "gpt-6-luna"] {
        let model = copilot(model_id);
        assert_eq!(model.api.as_str(), "openai-responses");
        assert_match_object(
            model,
            &serde_json::json!({
                "api": "openai-responses",
                "contextWindow": 1_000_000,
                "maxTokens": 128_000,
                "thinkingLevelMap": { "off": "none", "max": "max" },
            }),
        );
    }
}
