use super::*;

#[test]
fn scope_round_trips_with_levels() {
  let state = json!({ "scopedModels": [
      { "model": { "provider": "anthropic", "id": "claude-haiku-5-5" }, "thinkingLevel": "low" },
      { "model": { "provider": "openai-codex", "id": "gpt-6-sol" } }
  ]});
  let (scope, levels) = session_scope(Some(&state));
  let keys = vec![
    "anthropic/claude-haiku-5-5".to_string(),
    "openai-codex/gpt-6-sol".to_string(),
  ];
  assert_eq!(scope, Scope::Only(keys.clone()));
  assert_eq!(
    scoped_entries(&keys, &levels),
    vec![
      json!({ "model": { "provider": "anthropic", "id": "claude-haiku-5-5" }, "thinkingLevel": "low" }),
      json!({ "model": { "provider": "openai-codex", "id": "gpt-6-sol" } }),
    ]
  );
  assert_eq!(
    setting_patterns(&scope, &levels),
    vec!["anthropic/claude-haiku-5-5:low", "openai-codex/gpt-6-sol"]
  );
  assert_eq!(session_scope(Some(&json!({}))).0, Scope::All);
  assert_eq!(setting_patterns(&Scope::All, &levels).len(), 0);
}
