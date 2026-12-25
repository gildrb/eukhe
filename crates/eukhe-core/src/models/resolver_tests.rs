use super::*;

fn model(provider: &str, id: &str, name: &str) -> Model {
  serde_json::from_value(serde_json::json!({
      "id": id, "name": name, "api": "openai-completions", "provider": provider,
      "baseUrl": "", "reasoning": false, "input": [], "cost": {
          "input": 0, "output": 0, "cacheRead": 0, "cacheWrite": 0
      },
      "contextWindow": 100_000, "maxTokens": 8192
  }))
  .unwrap()
}

fn catalog() -> Vec<Model> {
  vec![
    model("anthropic", "claude-sonnet-4-5", "Sonnet"),
    model("anthropic", "claude-sonnet-4-5-20250929", "Sonnet dated"),
    model("local-inference", "z-ai/glm-5.3", "GLM"),
    model("openrouter", "openai/gpt-4o", "GPT-4o"),
  ]
}

#[test]
fn failover_candidates_order_by_catalog_after_current() {
  let mut catalog = catalog();
  catalog.push(model("zai", "z-ai/glm-5.3", "GLM via zai"));
  catalog.push(model("openrouter", "z-ai/glm-5.3", "GLM via openrouter"));
  catalog.push(model("zai", "z-ai/glm-5.3", "duplicate"));
  // Provider order comes from its first catalog appearance, even
  // when a different model introduced it. First matching entry wins.
  let candidates = |index: usize| failover_candidates(&catalog[index], &catalog);
  assert_eq!(candidates(2), [catalog[5].clone(), catalog[4].clone()]);
  assert_eq!(candidates(5), [catalog[4].clone(), catalog[2].clone()]);
  assert_eq!(candidates(4), [catalog[2].clone(), catalog[5].clone()]);
  let only = model("anthropic", "claude-sonnet-4-5", "Sonnet");
  assert_eq!(failover_candidates(&only, &catalog), Vec::<Model>::new());
}

#[test]
fn exact_and_fuzzy_matching() {
  let catalog = catalog();
  let exact = find_exact_model_reference_match("anthropic/claude-sonnet-4-5", &catalog);
  assert_eq!(exact.map(|m| m.id.as_ref()), Some("claude-sonnet-4-5"));
  // Bare id matches uniquely.
  assert_eq!(
    fuzzy_exact("claude-sonnet", &catalog, None).map(|m| m.id.as_ref()),
    Some("claude-sonnet-4-5")
  );
  // Aliases beat dated versions in fuzzy matching.
  let fuzzy = fuzzy_match_model("claude-sonnet", &catalog);
  assert_eq!(fuzzy.map(|m| m.id.as_ref()), Some("claude-sonnet-4-5"));
}

#[test]
fn model_selectors_use_the_input_boundaries() {
  let provider = model("team/\u{212a}", "éclair", "Lightning");
  let resolved = resolve_cli_model(
    Some("team/k"),
    "team/k/éclair",
    std::slice::from_ref(&provider),
  );
  assert_eq!(resolved.unwrap().model, &provider);

  let candidates = [
    model("p", "é12345678", "match"),
    model("p", "zzz-20251201", "match"),
  ];
  assert_eq!(
    fuzzy_match_model("match", &candidates),
    Some(&candidates[0])
  );
}

#[test]
fn scoped_patterns_and_thinking_levels() {
  let catalog = catalog();
  let patterns = vec!["claude-sonnet".to_string(), "z-ai/glm-5.3:high".to_string()];
  let scoped = resolve_model_scope_from_models(&patterns, &catalog);
  assert_eq!(scoped.len(), 2);
  assert_eq!(scoped[0].model.id.as_ref(), "claude-sonnet-4-5");
  assert!(scoped[0].thinking_level.is_none());
  assert_eq!(scoped[1].thinking_level, Some(ModelThinkingLevel::High));
}

#[test]
fn duplicate_globs_keep_first_level_and_only_misses_warn() {
  let catalog = catalog();
  let patterns = [
    "claude-sonnet*:high",
    "claude-sonnet*:low",
    "missing*",
    "z-ai/glm-5.3:bad",
  ]
  .map(str::to_owned);
  let matched = scope_matches(&patterns, &catalog);
  let high = Some(ModelThinkingLevel::High);
  assert_eq!(
    matched
      .models
      .iter()
      .map(|entry| (entry.model, entry.thinking_level))
      .collect::<Vec<_>>(),
    [
      (&catalog[0], high),
      (&catalog[1], high),
      (&catalog[2], None)
    ]
  );
  assert_eq!(
    matched.warnings,
    [
      "No models match pattern \"missing*\"",
      "Invalid thinking level \"bad\" in pattern \"z-ai/glm-5.3:bad\". Using default instead."
    ]
  );
}

#[test]
fn cli_provider_model_resolution() {
  let catalog = catalog();
  let resolved = resolve_cli_model(Some("anthropic"), "claude-sonnet-4-5", &catalog);
  assert_eq!(resolved.unwrap().model, &catalog[0]);

  let inferred = resolve_cli_model(None, "anthropic/claude-sonnet-4-5", &catalog);
  assert_eq!(inferred.unwrap().model, &catalog[0]);

  let unknown = resolve_cli_model(Some("nope"), "x", &catalog);
  assert!(unknown.unwrap_err().contains("Unknown provider"));

  // An id the provider does not carry is not found: no model runs
  // under an id the catalog does not have.
  let missing = resolve_cli_model(Some("anthropic"), "missing-model", &catalog);
  assert_eq!(
            missing.unwrap_err(),
            "Model \"anthropic/missing-model\" not found. Use \"eukhe model list\" to see available models."
        );
}

#[test]
fn provider_prefixed_model_ids_resolve_verbatim() {
  let catalog = vec![model(
    "empero",
    "empero/NemoChonk-Nano-95B-A7B-Preview",
    "NemoChonk",
  )];
  let resolved = resolve_cli_model(
    Some("empero"),
    "empero/NemoChonk-Nano-95B-A7B-Preview",
    &catalog,
  )
  .unwrap();
  assert_eq!(
    resolved.model.id.as_ref(),
    "empero/NemoChonk-Nano-95B-A7B-Preview"
  );
}

/// A selector that names a provider (`--provider`, or a `provider/`
/// prefix) resolves to the model of that id or to "not found": never
/// to a model whose id or name contains it (`OpenRouter`'s
/// `anthropic/claude-opus-4` is not `anthropic/claude-opus-4.8:batch`,
/// `qwen/qwen3-235b-a22b` not its `-thinking-2507`, Codex's
/// `gpt-5.3-codex` not `gpt-5.3-codex-spark`), with or without a level.
#[test]
fn a_selector_naming_a_provider_resolves_exactly_or_not_at_all() {
  let mut catalog = catalog();
  for (provider, id) in [
    ("openrouter", "anthropic/claude-opus-4.8:batch"),
    ("openrouter", "qwen/qwen3-235b-a22b-2507"),
    ("openrouter", "qwen/qwen3-235b-a22b-thinking-2507"),
    ("openai-codex", "gpt-5.3-codex-spark"),
    ("openai-codex", "gpt-5.4-codex"),
  ] {
    catalog.push(model(provider, id, id));
  }
  for (provider, selector, display) in [
    (
      Some("openrouter"),
      "anthropic/claude-opus-4",
      "openrouter/anthropic/claude-opus-4",
    ),
    (
      None,
      "openrouter/anthropic/claude-opus-4",
      "openrouter/anthropic/claude-opus-4",
    ),
    (
      Some("openrouter"),
      "anthropic/claude-opus-4:high",
      "openrouter/anthropic/claude-opus-4:high",
    ),
    (
      Some("openrouter"),
      "qwen/qwen3-235b-a22b",
      "openrouter/qwen/qwen3-235b-a22b",
    ),
    (
      None,
      "openrouter/qwen/qwen3-235b-a22b",
      "openrouter/qwen/qwen3-235b-a22b",
    ),
    (
      Some("openai-codex"),
      "gpt-5.3-codex",
      "openai-codex/gpt-5.3-codex",
    ),
    (
      None,
      "openai-codex/gpt-5.3-codex",
      "openai-codex/gpt-5.3-codex",
    ),
  ] {
    let resolved = resolve_cli_model(provider, selector, &catalog);
    assert_eq!(
      resolved.unwrap_err(),
      format!("Model \"{display}\" not found. Use \"eukhe model list\" to see available models."),
      "{provider:?} {selector}"
    );
  }
  // The ids the catalog has still resolve, a level suffix included.
  let resolved = |provider: Option<&str>, selector: &str| {
    let result = resolve_cli_model(provider, selector, &catalog).unwrap();
    (result.model.id.as_ref(), result.thinking_level)
  };
  assert_eq!(
    resolved(Some("openrouter"), "anthropic/claude-opus-4.8:batch"),
    ("anthropic/claude-opus-4.8:batch", None)
  );
  assert_eq!(
    resolved(None, "openai-codex/gpt-5.3-codex-spark:high"),
    ("gpt-5.3-codex-spark", Some(ModelThinkingLevel::High))
  );
  // A selector naming no provider keeps the shorthand match.
  assert_eq!(resolved(None, "claude-sonnet"), ("claude-sonnet-4-5", None));
}

/// Cloudflare AI Gateway's 8 dotted Claude ids, which its catalog once
/// listed, name its compiled dashed models: as `--provider` + `--model`,
/// as a `provider/id` selector (with a level), and as a reference. The
/// dotted id is no alias on another provider.
#[test]
fn cloudflare_dotted_claude_ids_name_the_dashed_models() {
  const DOTTED: [(&str, &str); 8] = [
    ("claude-fable-5.1", "claude-fable-5-1"),
    ("claude-haiku-4.5", "claude-haiku-4-5"),
    ("claude-opus-4.5", "claude-opus-4-5"),
    ("claude-opus-4.6", "claude-opus-4-6"),
    ("claude-opus-4.7", "claude-opus-4-7"),
    ("claude-opus-4.8", "claude-opus-4-8"),
    ("claude-sonnet-4.5", "claude-sonnet-4-5"),
    ("claude-sonnet-4.6", "claude-sonnet-4-6"),
  ];
  const PROVIDER: &str = "cloudflare-ai-gateway";
  assert_eq!(
    MODEL_ID_ALIASES.to_vec(),
    DOTTED
      .iter()
      .map(|(dotted, dashed)| (PROVIDER, *dotted, *dashed))
      .collect::<Vec<_>>()
  );
  let catalog = eukhe_models::transports::compiled_models();
  let named =
    |model: Option<&Model>| model.map(|model| (model.provider.clone(), model.id.to_string()));
  for (dotted, dashed) in DOTTED {
    let want = Some((PROVIDER.to_owned(), dashed.to_owned()));
    assert!(
      !catalog
        .iter()
        .any(|model| model.provider == PROVIDER && model.id.as_ref() == dotted),
      "{dotted} is no catalog id"
    );
    let flagged = resolve_cli_model(Some(PROVIDER), dotted, catalog).unwrap();
    assert_eq!(named(Some(flagged.model)), want, "--model {dotted}");
    assert_eq!(flagged.thinking_level, None);
    let selector = resolve_cli_model(None, &format!("{PROVIDER}/{dotted}:high"), catalog).unwrap();
    assert_eq!(
      named(Some(selector.model)),
      want,
      "{PROVIDER}/{dotted}:high"
    );
    assert_eq!(selector.thinking_level, Some(ModelThinkingLevel::High));
    let reference = find_exact_model_reference_match(&format!("{PROVIDER}/{dotted}"), catalog);
    assert_eq!(named(reference), want, "reference {dotted}");
    let elsewhere = resolve_cli_model(Some("anthropic"), dotted, catalog);
    assert!(elsewhere.is_err(), "anthropic/{dotted}");
  }
}

/// A provider's retired thinking-variant id (`X-thinking`) selects its
/// logical model `X`, with or without a level suffix; a model that
/// carries the id itself wins.
#[test]
fn thinking_variant_selectors_resolve_to_the_logical_model() {
  fn resolved<'a>(pattern: &str, catalog: &'a [Model]) -> (&'a str, Option<ModelThinkingLevel>) {
    let result = resolve_cli_model(Some("vercel-ai-gateway"), pattern, catalog).unwrap();
    (&result.model.id, result.thinking_level)
  }
  let mut catalog = catalog();
  catalog.push(model("vercel-ai-gateway", "alibaba/qwen3-max", "Qwen3 Max"));
  catalog.push(model(
    "vercel-ai-gateway",
    "alibaba/qwen3-max-preview",
    "Qwen3 Max Preview",
  ));
  assert_eq!(
    resolved("alibaba/qwen3-max-thinking", &catalog),
    ("alibaba/qwen3-max", None)
  );
  assert_eq!(
    resolved("alibaba/qwen3-max-thinking:high", &catalog),
    ("alibaba/qwen3-max", Some(ModelThinkingLevel::High))
  );
  catalog.push(model(
    "vercel-ai-gateway",
    "alibaba/qwen3-max-thinking",
    "Qwen3 Max Thinking",
  ));
  assert_eq!(
    resolved("alibaba/qwen3-max-thinking", &catalog).0,
    "alibaba/qwen3-max-thinking"
  );
}

#[test]
fn openrouter_slash_ids_resolve_without_provider_inference() {
  let catalog = catalog();
  let resolved = resolve_cli_model(None, "openai/gpt-4o", &catalog);
  assert_eq!(resolved.unwrap().model, &catalog[3]);
}

#[test]
fn initial_model_prefers_cli_flags() {
  let catalog = catalog();
  let options = InitialModelOptions {
    cli_provider: Some("anthropic"),
    cli_model: Some("claude-sonnet-4-5"),
    scoped_models: &[],
    is_continuing: false,
    default_provider: Some("openrouter"),
    default_model_id: Some("openai/gpt-4o"),
    all_models: &catalog,
    available_models: &catalog,
  };
  let model = find_initial_model(&options).expect("flagged model resolves");
  assert_eq!(model.provider, "anthropic");
  assert_eq!(model.id.as_ref(), "claude-sonnet-4-5");
}

#[test]
fn initial_model_saved_default_wins_over_provider_default() {
  let catalog = catalog();
  let options = InitialModelOptions {
    cli_provider: None,
    cli_model: None,
    scoped_models: &[],
    is_continuing: false,
    default_provider: Some("anthropic"),
    default_model_id: Some("claude-sonnet-4-5"),
    all_models: &catalog,
    available_models: &catalog,
  };
  let model = find_initial_model(&options).expect("saved default resolves");
  assert_eq!(model.provider, "anthropic");
  assert_eq!(model.id.as_ref(), "claude-sonnet-4-5");
}

#[test]
fn initial_model_rebuilds_missing_saved_id_on_template() {
  let catalog = catalog();
  let options = InitialModelOptions {
    cli_provider: None,
    cli_model: None,
    scoped_models: &[],
    is_continuing: false,
    default_provider: Some("anthropic"),
    default_model_id: Some("claude-future-model"),
    all_models: &catalog,
    available_models: &catalog,
  };
  let model = find_initial_model(&options).expect("template rebuild resolves");
  assert_eq!(model.provider, "anthropic");
  assert_eq!(model.id.as_ref(), "claude-future-model");
}

#[test]
fn initial_model_falls_back_to_a_provider_default_then_first_available() {
  let mut catalog = catalog();
  catalog.push(model("zai", "glm-5.3", "GLM"));
  // The first available provider default (zai's glm-5.3) wins.
  let options = InitialModelOptions {
    cli_provider: None,
    cli_model: None,
    scoped_models: &[],
    is_continuing: false,
    default_provider: None,
    default_model_id: None,
    all_models: &catalog,
    available_models: &catalog,
  };
  let model = find_initial_model(&options).expect("provider default resolves");
  assert_eq!(
    (model.provider.as_str(), model.id.as_ref()),
    ("zai", "glm-5.3")
  );
  // Without one, the first available model takes over.
  let available: Vec<Model> = catalog
    .iter()
    .filter(|model| model.provider == "anthropic")
    .cloned()
    .collect();
  let fallback = InitialModelOptions {
    available_models: &available,
    ..options
  };
  let model = find_initial_model(&fallback).expect("first available resolves");
  assert_eq!(model.provider, "anthropic");
  assert_eq!(model.id.as_ref(), "claude-sonnet-4-5");
  // An empty available catalog resolves to nothing.
  let empty = InitialModelOptions {
    available_models: &[],
    ..options
  };
  assert_eq!(find_initial_model(&empty), None);
}

#[test]
fn initial_model_scope_prefers_saved_default_in_scope() {
  let catalog = catalog();
  let scoped =
    resolve_model_scope_from_models(&["claude-sonnet".to_string(), "glm".to_string()], &catalog);
  let options = InitialModelOptions {
    cli_provider: None,
    cli_model: None,
    scoped_models: &scoped,
    is_continuing: false,
    default_provider: Some("local-inference"),
    default_model_id: Some("z-ai/glm-5.3"),
    all_models: &catalog,
    available_models: &catalog,
  };
  let model = find_initial_model(&options).expect("scoped model resolves");
  assert_eq!(model.provider, "local-inference");
  // The saved default is in scope and wins over scoped order.
  assert_eq!(model.id.as_ref(), "z-ai/glm-5.3");
  // A continued session skips the scope entirely.
  let continued = InitialModelOptions {
    is_continuing: true,
    ..options
  };
  let model = find_initial_model(&continued).expect("saved default resolves");
  assert_eq!(model.provider, "local-inference");
  assert_eq!(model.id.as_ref(), "z-ai/glm-5.3");
}
