use std::sync::Arc;

use super::super::{create_models, join_refreshed_models};
use crate::providers::models::refresh::OVERLAY_FILE_NAME;
use crate::providers::models::ModelRegistry;

#[test]
fn live_overlay_replaces_metadata_and_withdraws_only_discovered_models() -> anyhow::Result<()> {
  let dir = tempfile::tempdir()?;
  let pinned = ModelRegistry::built_in_catalog_models()
    .iter()
    .find(|model| model.provider == "anthropic" && model.id.as_ref() == "claude-haiku-5-5")
    .ok_or_else(|| anyhow::anyhow!("missing pinned model"))?;
  let mut discovered = pinned.clone();
  discovered.id = "claude-live-test".into();
  discovered.max_tokens = 123;
  let mut withdrawn = discovered.clone();
  withdrawn.id = "claude-withdrawn-test".into();
  let overlay = serde_json::json!({
    "refreshedAt": "2026-11-13T09:00:00.000Z",
    "providers": { "anthropic": [discovered, withdrawn] }
  });
  std::fs::write(dir.path().join(OVERLAY_FILE_NAME), overlay.to_string())?;
  std::fs::write(
    dir.path().join("models.json"),
    r#"{"providers":{"anthropic":{
      "baseUrl":"https://example.invalid","api":"anthropic-messages","apiKey":"test",
      "modelOverrides":{"claude-live-test":{"name":"Configured"}},
      "models":[{"id":"claude-custom-test","name":"Local"}]
    }}}"#,
  )?;
  let session = create_models(dir.path());
  let models = &session.models;
  let provider = models
    .get_provider("anthropic")
    .ok_or_else(|| anyhow::anyhow!("missing anthropic provider"))?;
  let lookup = |id: &str| models.get_model("anthropic", id);
  let metadata = || lookup(&discovered.id).map(|model| (model.name, model.max_tokens));
  assert_eq!(metadata(), Some(("Configured".into(), 123)));
  assert!(lookup(&withdrawn.id).is_some());
  let original = lookup(&pinned.id);
  let custom = lookup("claude-custom-test");
  assert!(original.is_some() && custom.is_some());

  discovered.max_tokens = 456;
  join_refreshed_models(models, std::slice::from_ref(&discovered));
  assert_eq!(metadata(), Some(("Configured".into(), 456)));
  assert!(lookup(&withdrawn.id).is_none());

  join_refreshed_models(models, &[]);
  assert!(lookup(&discovered.id).is_none());
  assert_eq!(lookup(&pinned.id), original);
  assert_eq!(lookup("claude-custom-test"), custom);
  assert!(models
    .get_provider("anthropic")
    .is_some_and(|current| Arc::ptr_eq(&provider, &current)));
  Ok(())
}
