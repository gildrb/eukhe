use super::*;

#[test]
fn normalizes_session_name() {
  assert_eq!(
    normalize_requested_rlm_subagent_session_name(Some("  worker "), "rlm.spawn").unwrap(),
    Some("worker".to_string())
  );
  assert_eq!(
    normalize_requested_rlm_subagent_session_name(None, "rlm.spawn").unwrap(),
    None
  );
  assert!(normalize_requested_rlm_subagent_session_name(Some("   "), "rlm.spawn").is_err());
  let long = "x".repeat(65);
  assert!(normalize_requested_rlm_subagent_session_name(Some(&long), "rlm.spawn").is_err());
}

#[test]
fn normalizes_thinking_and_model() {
  assert_eq!(
    normalize_requested_rlm_subagent_thinking_level(Some("Medium"), "rlm.spawn").unwrap(),
    Some("medium")
  );
  assert!(normalize_requested_rlm_subagent_thinking_level(Some("nope"), "rlm.spawn").is_err());
  assert!(normalize_requested_rlm_subagent_model(Some("  "), "rlm.spawn").is_err());
  assert_eq!(
    normalize_requested_rlm_subagent_model(Some(" z-ai/glm-5.3 "), "rlm.spawn").unwrap(),
    Some("z-ai/glm-5.3".to_string())
  );
}

#[test]
fn default_session_name_shape() {
  let name = create_default_rlm_subagent_session_name("Fix the API!!  Now", "sub-1234567890abcdef");
  assert!(name.starts_with("subagent-fix-the-api-now-"));
  assert!(name.ends_with("cdef"));
  assert!(name.chars().count() <= 64);
}

#[test]
fn model_matches_ranked_and_capped() {
  let models = vec![
    RlmModelInfo {
      provider: "a".into(),
      id: "glm-5.3".into(),
      name: "GLM 5.3".into(),
    },
    RlmModelInfo {
      provider: "pi".into(),
      id: "glm-5.3-turbo".into(),
      name: "GLM".into(),
    },
  ];
  let matches = find_rlm_model_matches("glm-5.3", &models, 8);
  assert_eq!(matches.len(), 2);
  assert_eq!(
    matches[0].selector, "a/glm-5.3",
    "exact selector match ranks first"
  );
  let matches = find_rlm_model_matches("", &models, 1);
  assert_eq!(matches.len(), 1, "empty query lists up to the limit");
  let mut reversed = models;
  reversed.reverse();
  let matches = find_rlm_model_matches("", &reversed, 1);
  assert_eq!(matches[0].selector, "a/glm-5.3");
  assert_eq!(find_rlm_model_matches("", &reversed, 0), Vec::new());

  let duplicate = RlmModelInfo {
    name: "AAA".into(),
    ..reversed[1].clone()
  };
  reversed.push(duplicate);
  let matches = find_rlm_model_matches("glm-5.3", &reversed, 1);
  assert_eq!(matches[0].name, "GLM 5.3");
}

#[test]
fn short_form_resolution_and_error_text() {
  let models = vec![
    RlmModelInfo {
      provider: "local-inference".into(),
      id: "z-ai/glm-5.3".into(),
      name: "GLM".into(),
    },
    RlmModelInfo {
      provider: "a".into(),
      id: "glm-5.3".into(),
      name: "GLM".into(),
    },
  ];
  assert!(find_unique_rlm_short_form_model_match("glm-5.3", &models, None).is_none());
  let one = &models[..1];
  let fallback = &models[0];
  assert!(
    find_unique_rlm_short_form_model_match("glm-5.3", &models, Some(fallback)).is_none(),
    "an ambiguous short form must not resolve through the matching parent model"
  );
  let resolved =
    find_unique_rlm_short_form_model_match("glm-5.3", one, None).map(super::RlmModelInfo::selector);
  assert_eq!(resolved.as_deref(), Some("local-inference/z-ai/glm-5.3"));
  assert_eq!(
    find_unique_rlm_short_form_model_match("glm-5.3", &[], Some(fallback)),
    Some(fallback),
    "a matching parent resolves the reference when the catalog has no matches"
  );
  assert!(
    find_unique_rlm_short_form_model_match("other", &[], Some(fallback)).is_none(),
    "a nonmatching parent does not resolve a reference when the catalog has no matches"
  );
  let message = format_rlm_model_unavailable_error("glm-5.3", "spawn", &models);
  assert!(message.contains("close matches"));
}
