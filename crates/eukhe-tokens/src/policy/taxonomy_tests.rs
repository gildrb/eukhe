use super::*;

fn identity(
  class: &'static str,
  family: Option<&'static str>,
  revision: Option<Revision>,
) -> ModelIdentity {
  ModelIdentity {
    class,
    family,
    revision,
  }
}

// Identity cases (the logical id, effort and thinking-variant facts are
// not kept here).
#[test]
fn extracts_dashed_revisions_and_classifies_namespaced_ids_by_bare_name() {
  let opus = identity("anthropic", Some("opus"), Some([4, 6, 0]));
  assert_eq!(classify_model("anthropic", "claude-opus-4-6"), opus);
  assert_eq!(
    classify_model("openrouter", "anthropic/claude-opus-4-6"),
    opus
  );
}

#[test]
fn class_namespace_does_not_compete_with_the_product_family() {
  assert_eq!(
    classify_model("litellm", "mistral.mixtral-8x7b-instruct-v0:1"),
    identity("mistral", Some("mixtral"), None)
  );
  assert_eq!(
    classify_model("litellm", "mistral.mistral-large-2402-v1:0"),
    identity("mistral", Some("mistral"), None)
  );
}

#[test]
fn bare_o_series_names_carry_no_revision() {
  assert_eq!(
    classify_model("openai", "o3"),
    identity("openai", Some("o-series"), None)
  );
  assert_eq!(
    classify_model("openai", "o3-mini"),
    identity("openai", Some("o-series"), Some([3, 0, 0]))
  );
}

#[test]
fn deepseek_v4_revisions_ignore_suffixes_and_flash_aliases_resolve_to_v4_1() {
  let flash = |revision| identity("deepseek", Some("flash"), revision);
  assert_eq!(
    classify_model("opencode-zen", "deepseek-v4-flash-free"),
    flash(Some([4, 0, 0]))
  );
  assert_eq!(
    classify_model("openrouter", "deepseek/deepseek-v4-flash-0731"),
    flash(Some([4, 0, 0]))
  );
  assert_eq!(
    classify_model("cline-pass", "deepseek-v4.1-flash"),
    flash(Some([4, 1, 0]))
  );
  for provider in ["deepseek", "opencode-go"] {
    assert_eq!(
      classify_model(provider, "deepseek-flash"),
      flash(Some([4, 1, 0]))
    );
  }
  assert_eq!(classify_model("custom", "deepseek-flash"), flash(None));
  assert_eq!(
    classify_model("deepseek", "deepseek-r1"),
    identity("deepseek", Some("r1"), None)
  );
}

#[test]
fn bounded_matchers_do_not_fire_on_substrings() {
  assert_eq!(
    classify_model("test", "anthropicology").class,
    UNKNOWN_CLASS
  );
  assert_eq!(classify_model("test", "deepseeker").class, UNKNOWN_CLASS);
}

#[test]
fn gpt_oss_outranks_the_gpt_prefix() {
  assert_eq!(classify_model("openai", "gpt-oss-120b").class, "gpt-oss");
}

#[test]
fn zai_vendor_prefixed_bare_ids_classify_as_glm() {
  assert_eq!(
    classify_model("mistral", "zai-glm-5-2"),
    identity("glm", None, Some([5, 2, 0]))
  );
  assert_eq!(
    classify_model("cerebras", "zai-glm-4.7"),
    identity("glm", None, Some([4, 7, 0]))
  );
}

#[test]
fn kimi_k3_skus_and_selectors_retain_k3_identity() {
  let k3 = identity("kimi", Some("k3"), None);
  for (provider, model) in [
    ("", "k3"),
    ("", "kimi-code/k3"),
    ("", "kimi-coding/k3"),
    ("kimi-code", "k3"),
    ("kimi-coding", "K3"),
    ("", "k3-256k"),
    ("", "K3-256K"),
    ("", "kimi-code/k3-256k"),
    ("", "kimi-coding/K3-256K"),
    ("kimi-code", "k3-256k"),
    ("kimi-coding", "K3-256K"),
  ] {
    assert_eq!(classify_model(provider, model), k3, "{provider}/{model}");
  }
  for (provider, model) in [
    ("", "k3.1-pro"),
    ("kimi-code", "k3.1-pro"),
    ("kimi-code", "k3.1-pro-highspeed"),
  ] {
    assert_eq!(
      classify_model(provider, model),
      identity("kimi", Some("k3"), Some([3, 1, 0])),
      "{provider}/{model}"
    );
  }
  for model in [
    "k30",
    "k3-custom",
    "k3anthropic",
    "k3-256",
    "k3-256kb",
    "k3-256k-custom",
    "kimi-code/k3-256kb",
  ] {
    assert_eq!(
      classify_model("", model),
      identity(UNKNOWN_CLASS, None, None),
      "{model}"
    );
  }
  assert_eq!(classify_model("moonshot", "kimi-k3"), k3);
}

#[test]
fn variant_suffixes_collapse_to_the_logical_id() {
  assert_eq!(
    collapse_variant_id("vercel-ai-gateway", "glm-4.6-thinking"),
    "glm-4.6"
  );
  assert_eq!(
    classify_model("vercel-ai-gateway", "glm-4.6-thinking").class,
    "glm"
  );
  // qwen3.6-max is a product SKU, not an effort variant.
  assert_eq!(
    collapse_variant_id("alibaba-token-plan", "qwen3.6-max"),
    "qwen3.6-max"
  );
  assert_eq!(collapse_variant_id("openai", "gpt-5.5-High"), "gpt-5.5");
  // Cursor's effort lane: the effort sits before the `-fast` lane token.
  assert_eq!(
    collapse_variant_id("cursor", "gpt-5.5-high-fast"),
    "gpt-5.5-fast"
  );
  assert_eq!(
    collapse_variant_id("openai", "gpt-5.5-high-fast"),
    "gpt-5.5-high-fast"
  );
}

/// Only a thinking suffix names a thinking variant; the logical id
/// keeps the selector's spelling.
#[test]
fn thinking_variants_name_their_logical_model() {
  assert_eq!(
    thinking_variant_logical_id("vercel-ai-gateway", "alibaba/Qwen3-Max-Thinking").as_deref(),
    Some("alibaba/Qwen3-Max")
  );
  assert_eq!(thinking_variant_logical_id("openai", "gpt-5.5-high"), None);
  assert_eq!(
    thinking_variant_logical_id("vercel-ai-gateway", "alibaba/qwen3-max"),
    None
  );
}

#[test]
fn reviewed_overrides_pin_identity() {
  assert_eq!(
    classify_model("openai", "daybreak-blue-latest"),
    identity(UNKNOWN_CLASS, None, Some([5, 6, 0]))
  );
  assert_eq!(
    classify_model("openai", "gpt-daybreak-blue-latest").revision,
    Some([5, 6, 0])
  );
  assert_eq!(classify_model("kilo", "qwq-32b").class, "qwen");
  for (model, revision) in [
    ("Bonsai-27B", [3, 6, 0]),
    ("PrismML/Ternary-Bonsai-27B-q2_0", [3, 6, 0]),
    ("local/prefix-Ternary-BONSAI-2-27B-Q5_K_S.gguf", [3, 8, 0]),
  ] {
    assert_eq!(
      classify_model("custom-local", model),
      identity("qwen", None, Some(revision))
    );
  }
  for model in [
    "bonsai-270b",
    "bonsai-2-270b",
    "ternary-bonsai-270b-q4_k_m.gguf",
    "namespace/bonsai-7b",
  ] {
    assert_eq!(
      classify_model("llama.cpp", model),
      identity(UNKNOWN_CLASS, None, None),
      "{model}"
    );
  }
}

#[test]
fn bedrock_dotted_ids_keep_their_vendor() {
  for id in ["us.xai.grok-4.6", "global.xai.grok-4.6", "xai.grok-4.6"] {
    assert_eq!(
      classify_model("amazon-bedrock", id),
      identity("xai", Some("grok"), Some([4, 6, 0])),
      "{id}"
    );
  }
  assert_eq!(
    classify_model("sambanova", "Meta-Llama-3.3-70B-Instruct"),
    identity("meta", Some("llama"), None)
  );
}

#[test]
fn glob_matching_is_anchored() {
  assert!(glob_match("*opus*", "claude-opus-4-6"));
  assert!(glob_match("gpt-*", "gpt-5"));
  assert!(!glob_match("gpt-*", "chatgpt-5"));
  assert!(glob_match("o1", "o1"));
  assert!(!glob_match("o1", "o1-mini"));
  assert!(glob_match("*k3.1-pro", "kimi-k3.1-pro"));
  assert!(!glob_match("*k3.1-pro", "k3.1-pro-highspeed"));
  assert!(glob_match("a*b*c", "abc"));
  assert!(!glob_match("a*bc*c", "abc"));
}
