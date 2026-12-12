//! Agreement with the reference implementation's policy code (credited in
//! THIRD-PARTY-NOTICES) over two catalogs: the reference implementation's
//! bundled catalog and Eukhe's (`crates/eukhe-ai/src/providers/data/*.json`
//! plus `crates/eukhe-models/tests/fixtures/catalog.v1.json`).
//!
//! The fixtures were generated at reference commit c28b3e3 by one bun process
//! running the reference catalog's TypeScript unchanged (a copy of its
//! sources with two workspace-heavy modules stubbed: `identity/index.ts`
//! re-exporting only `classifyModel`, `utils.ts` only `isRecord`):
//!
//! - `fixtures/reference_model_tokenizers.json`: for every bundled reference
//!   model (decoded with the reference `model-catalog-format.ts`) the
//!   provider, id, wire id (`requestModelId`, when it differs), the
//!   materialized `Model.tokenizer` and `resolveModelTokenizer(wire id,
//!   provider)`; for every Eukhe catalog `(provider, id)` the
//!   `resolveModelTokenizer(id, provider)`.
//! - `fixtures/reference_image_rules.json`: for every Eukhe and reference
//!   catalog `(provider, id, api)`, plus wire-only targets, the reference
//!   `resolveImageTokenization` (as a key into the distinct rules) and
//!   `resolveThinkingReplayTokens`.
//!
//! The fixtures pin the reference policy at that revision. Live catalog
//! membership changes independently of the policy.

use eukhe_tokens::{
    AutoLevel, ImageTokenization, ModelRef, ModelTokenizer, PatchSizing, ThinkingReplayTokens,
    resolve_image_tokenization, resolve_model_tokenizer, resolve_thinking_replay_tokens,
};
use serde_json::Value;

const TOKENIZERS: &str = include_str!("fixtures/reference_model_tokenizers.json");
const IMAGE_RULES: &str = include_str!("fixtures/reference_image_rules.json");

fn parse(fixture: &str) -> Value {
    serde_json::from_str(fixture).expect("fixture is JSON")
}

fn rows<'a>(fixture: &'a Value, key: &str) -> &'a [Value] {
    fixture[key].as_array().expect("fixture rows")
}

fn text(value: &Value) -> &str {
    value.as_str().expect("fixture string")
}

fn tokenizer_name(model_id: &str, provider: &str) -> Option<&'static str> {
    resolve_model_tokenizer(model_id, provider).map(ModelTokenizer::name)
}

#[test]
fn reference_bundled_catalog_tokenizers_agree() {
    let fixture = parse(TOKENIZERS);
    let rows = rows(&fixture, "reference_catalog");
    let mut mismatches = Vec::new();
    let mut copied_pins = 0;
    for row in rows {
        let (provider, id) = (text(&row[0]), text(&row[1]));
        let wire = row[2].as_str().unwrap_or(id);
        let (materialized, expected) = (row[3].as_str(), row[4].as_str());
        let actual = tokenizer_name(wire, provider);
        if actual != expected {
            mismatches.push(format!(
                "{provider}/{id}: reference {expected:?}, eukhe {actual:?}"
            ));
        }
        // The reference generator keeps a copied tokenizer only on ids its
        // policy cannot classify (GitLab Duo aliases of Claude models and the
        // like).
        if materialized != expected {
            assert_eq!(
                expected, None,
                "{provider}/{id} materializes {materialized:?}"
            );
            copied_pins += 1;
        }
    }
    assert!(rows.len() > 5000, "{} reference rows", rows.len());
    assert_eq!(copied_pins, 16);
    assert!(
        mismatches.is_empty(),
        "{} mismatches:\n{}",
        mismatches.len(),
        mismatches.join("\n")
    );
}

#[test]
fn eukhe_catalog_tokenizers_agree_with_reference() {
    let fixture = parse(TOKENIZERS);
    let mut mismatches = Vec::new();
    for row in rows(&fixture, "eukhe_catalog") {
        let (provider, id, expected) = (text(&row[0]), text(&row[1]), row[2].as_str());
        let actual = tokenizer_name(id, provider);
        if actual != expected {
            mismatches.push(format!(
                "{provider}/{id}: reference {expected:?}, eukhe {actual:?}"
            ));
        }
    }
    assert!(
        mismatches.is_empty(),
        "{} mismatches:\n{}",
        mismatches.len(),
        mismatches.join("\n")
    );
}

fn sizing(value: &Value) -> PatchSizing {
    PatchSizing {
        max_edge: number(&value["maxEdge"]),
        patch_budget: value.get("patchBudget").map(number),
    }
}

fn number(value: &Value) -> u32 {
    u32::try_from(value.as_u64().expect("integer")).expect("u32")
}

/// The reference `ImageTokenization` JSON as the Rust rule.
fn image_rule(rule: &Value) -> ImageTokenization {
    let verified = rule
        .get("verified")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    match text(&rule["regime"]) {
        "openai-patch" => ImageTokenization::OpenAiPatch {
            multiplier: rule["multiplier"].as_f64().expect("multiplier"),
            low: sizing(&rule["low"]),
            high: sizing(&rule["high"]),
            original: sizing(&rule["original"]),
            auto: match text(&rule["auto"]) {
                "high" => AutoLevel::High,
                "original" => AutoLevel::Original,
                other => panic!("auto {other}"),
            },
            verified,
        },
        "anthropic-patch" => ImageTokenization::AnthropicPatch {
            max_edge: number(&rule["maxEdge"]),
            max_tokens: number(&rule["maxTokens"]),
            verified,
        },
        "deepseek-patch" => ImageTokenization::DeepSeekPatch {
            patch_size: number(&rule["patchSize"]),
            downsample: number(&rule["downsample"]),
            max_tokens: number(&rule["maxTokens"]),
            min_pixels: number(&rule["minPixels"]),
            verified,
        },
        "fixed" => ImageTokenization::Fixed {
            tokens: number(&rule["tokens"]),
            verified,
        },
        other => panic!("regime {other}"),
    }
}

#[test]
fn image_and_thinking_replay_rules_agree_with_reference() {
    let fixture = parse(IMAGE_RULES);
    let rules = fixture["rules"].as_object().expect("rules");
    let rows = rows(&fixture, "rows");
    let mut mismatches = Vec::new();
    for row in rows {
        let (provider, id, api) = (text(&row[1]), text(&row[2]), text(&row[3]));
        let model = ModelRef { id, provider, api };
        let expected = row[4].as_str().map(|key| image_rule(&rules[key]));
        let actual = resolve_image_tokenization(model);
        if actual != expected {
            mismatches.push(format!(
                "{provider}/{id} ({api}) image: reference {expected:?}, eukhe {actual:?}"
            ));
        }
        let replay = match text(&row[5]) {
            "output" => ThinkingReplayTokens::Output,
            "signature" => ThinkingReplayTokens::Signature,
            other => panic!("thinking replay {other}"),
        };
        if resolve_thinking_replay_tokens(model) != replay {
            mismatches.push(format!(
                "{provider}/{id} ({api}) thinking replay: reference {replay:?}"
            ));
        }
    }
    assert!(rows.len() > 7000, "{} image rows", rows.len());
    assert!(
        mismatches.is_empty(),
        "{} mismatches:\n{}",
        mismatches.len(),
        mismatches.join("\n")
    );
}
