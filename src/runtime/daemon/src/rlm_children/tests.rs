use super::*;

/// Regression: the global `rlmMaxDepth` was saved but never applied;
/// a new session now starts from it.
#[test]
fn new_sessions_start_from_the_global_rlm_max_depth() {
  let dir = tempfile::TempDir::new().unwrap();
  let read = || {
    configured_rlm_max_depth(&eukhe_core::resources::settings::SettingsManager::create(
      dir.path(),
      dir.path(),
    ))
  };
  let unset = read();
  std::fs::write(dir.path().join("settings.json"), r#"{"rlmMaxDepth": 5}"#).unwrap();
  assert_eq!([unset, read()], [DEFAULT_RLM_MAX_DEPTH, 5]);
}
