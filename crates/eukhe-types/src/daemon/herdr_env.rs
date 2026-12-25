use std::collections::BTreeMap;

pub const HERDR_CLIENT_ENV_KEYS: [&str; 7] = [
  "HERDR_ENV",
  "HERDR_PANE_ID",
  "HERDR_SOCKET_PATH",
  "HERDR_TAB_ID",
  "HERDR_WORKSPACE_ID",
  "HERDR_PI_IDLE_DEBOUNCE_MS",
  "HERDR_PI_RETRY_GRACE_MS",
];

#[must_use]
pub fn collect_client_env(source: impl Fn(&str) -> Option<String>) -> BTreeMap<String, String> {
  let mut env = BTreeMap::new();
  for key in HERDR_CLIENT_ENV_KEYS {
    if let Some(value) = source(key).filter(|value| !value.is_empty()) {
      env.insert(key.to_string(), value);
    }
  }
  env
}

#[must_use]
pub fn filter_client_env(env: &BTreeMap<String, String>) -> BTreeMap<String, String> {
  env
    .iter()
    .filter(|(key, value)| HERDR_CLIENT_ENV_KEYS.contains(&key.as_str()) && !value.is_empty())
    .map(|(key, value)| (key.clone(), value.clone()))
    .collect()
}
#[cfg(test)]
#[path = "herdr_env_tests.rs"]
mod tests;
