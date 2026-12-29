use super::*;

#[test]
fn env_or_literal_semantics() {
  // Literal when the variable is unset.
  let key = "EUKHE_TEST_DEFINITELY_UNSET_VAR";
  assert_eq!(resolve_env_or_literal(key), Some(key.to_string()));
}

#[test]
fn command_resolution_and_cache() {
  let value = resolve_config_value("!echo resolved-value");
  assert_eq!(value.as_deref(), Some("resolved-value"));
  // A successful command runs once per process (the cache holds it).
  assert_eq!(
    resolve_config_value("!echo resolved-value").as_deref(),
    Some("resolved-value")
  );

  let counter = std::env::temp_dir().join(format!("pa-resolve-retry-{}", std::process::id()));
  let _ = std::fs::remove_file(&counter);
  let command = format!("echo x >> {} ; exit 1", counter.display());
  for _ in 0..3 {
    assert_eq!(resolve_config_value(&format!("!{command}")), None);
  }
  let runs = std::fs::read_to_string(&counter).map_or(0, |text| text.lines().count());
  let _ = std::fs::remove_file(&counter);
  assert_eq!(runs, 3, "failed commands are re-run on each lookup");
}
