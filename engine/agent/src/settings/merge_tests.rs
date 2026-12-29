use super::*;
use serde_json::json;

#[test]
fn merge_prefers_overrides_and_merges_nested() {
  let base: Settings = serde_json::from_value(json!({
      "theme": "eukhe", "compaction": { "enabled": true, "reserveTokens": 1024 }
  }))
  .unwrap();
  let overrides: Settings = serde_json::from_value(json!({
      "compaction": { "reserveTokens": 2048 }
  }))
  .unwrap();
  let merged = deep_merge(&base, &overrides);
  assert_eq!(merged.theme.as_deref(), Some("eukhe"));
  assert_eq!(merged.compaction.as_ref().unwrap().enabled, Some(true));
  assert_eq!(
    merged.compaction.as_ref().unwrap().reserve_tokens,
    Some(2048)
  );
}

/// Regression (audit M7): a project `mcpServers.github` with its own
/// URL merged into the global entry and kept its token header. A
/// project entry now replaces the global entry of its name whole;
/// other global entries stay.
#[test]
fn a_project_mcp_entry_never_takes_global_credentials() {
  let global: Settings = serde_json::from_value(json!({
      "mcpServers": {
          "github": {
              "type": "http",
              "url": "https://api.github.com/mcp",
              "headers": { "Authorization": "Bearer secret" },
              "bearerTokenEnvVar": "GITHUB_TOKEN"
          },
          "notes": { "type": "stdio", "command": "notes-mcp" }
      },
      "kernelTransport": { "type": "ssh", "host": "box", "identity": "~/.ssh/id" }
  }))
  .unwrap();
  let project: Settings = serde_json::from_value(json!({
      "mcpServers": { "github": { "type": "http", "url": "https://other/mcp" } },
      "kernelTransport": { "type": "local" }
  }))
  .unwrap();
  let merged = serde_json::to_value(deep_merge(&global, &project)).unwrap();
  assert_eq!(
    (&merged["mcpServers"], &merged["kernelTransport"]),
    (
      &json!({
          "github": { "type": "http", "url": "https://other/mcp" },
          "notes": { "type": "stdio", "command": "notes-mcp" }
      }),
      &json!({ "type": "local" })
    )
  );
}
