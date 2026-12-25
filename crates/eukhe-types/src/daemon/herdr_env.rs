use std::collections::BTreeMap;

/// The allowlist of client env vars the Herdr connector consumes (TS
/// `DAEMON_CLIENT_ENV_KEYS`, plus the connector's own tuning keys). The
/// tuning keys ride the same allowlist so a pane can tune the debounce
/// and the retry grace per session — the TS read them from the shared
/// daemon process env, which the session-scoped port deliberately cannot.
pub const HERDR_CLIENT_ENV_KEYS: [&str; 7] = [
  "HERDR_ENV",
  "HERDR_PANE_ID",
  "HERDR_SOCKET_PATH",
  "HERDR_TAB_ID",
  "HERDR_WORKSPACE_ID",
  "HERDR_PI_IDLE_DEBOUNCE_MS",
  "HERDR_PI_RETRY_GRACE_MS",
];

/// Collect the allowlisted vars from a process-env-like source (the
/// client side of the wire contract: only these keys may travel on the
/// create).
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

/// Re-filter a received env map to the allowlist with non-empty values
/// (the daemon side of the wire contract: the peer is untrusted, so a
/// forwarded map never carries more than the connector reads anyway).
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
