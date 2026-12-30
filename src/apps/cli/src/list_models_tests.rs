use super::*;

#[test]
fn token_count_formats() {
  assert_eq!(format_token_count(100), "100");
  assert_eq!(format_token_count(128_000), "128K");
  assert_eq!(format_token_count(163_840), "163.8K");
  assert_eq!(format_token_count(1_310_720), "1.3M");
  assert_eq!(format_token_count(1_000_000), "1M");
  assert_eq!(format_token_count(4_000), "4K");
}

#[test]
fn a_luna_only_refresh_does_not_deny_astra() {
  let catalog = eukhe_core::providers::models::ModelRegistry::built_in_catalog_models();
  let astra = catalog
    .iter()
    .find(|model| model.provider == "openai-codex" && model.id.as_ref() == "gpt-6.3-astra")
    .expect("Astra in the subscription catalog");
  let overlay = serde_json::from_str(
    r#"{"refreshedAt":"now","providers":{},"offered":{"openai-codex":["gpt-6-luna"]}}"#,
  )
  .expect("cached provider listing");
  let output = table_text(std::slice::from_ref(astra), &overlay);
  assert!(output
    .lines()
    .any(|row| row.contains("gpt-6.3-astra") && row.contains("not listed")));
  assert!(!output.contains("unavailable"));
}
