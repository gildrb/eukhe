use super::*;
use std::sync::Mutex;

/// A panel handle over a dead channel: the dispatch tests script the
/// hook, so no request ever crosses the channel.
fn panel() -> crate::auth_panel::AuthPanelHandle {
  let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
  crate::auth_panel::AuthPanelHandle::new(tx)
}

/// A scripted hook recording the calls it served.
struct ScriptedAuth {
  log: Arc<Mutex<Vec<(String, String)>>>,
}

impl ClientAuthCommands for ScriptedAuth {
  fn login(&self, server: &str, _panel: crate::auth_panel::AuthPanelHandle) -> AuthFuture {
    self
      .log
      .lock()
      .unwrap()
      .push(("login".to_string(), server.to_string()));
    let answer = format!("Connected {server}.");
    Box::pin(async move { Ok(answer) })
  }

  fn paste_token(&self, server: &str, _panel: crate::auth_panel::AuthPanelHandle) -> AuthFuture {
    self
      .log
      .lock()
      .unwrap()
      .push(("paste".to_string(), server.to_string()));
    let answer = format!("Connected {server}.");
    Box::pin(async move { Ok(answer) })
  }

  fn logout(&self, server: &str) -> AuthFuture {
    self
      .log
      .lock()
      .unwrap()
      .push(("logout".to_string(), server.to_string()));
    let answer = format!("Disconnected {server}.");
    Box::pin(async move { Ok(answer) })
  }
}

/// A hook that fails, to cover the error surfacing.
struct FailingAuth;

impl ClientAuthCommands for FailingAuth {
  fn login(&self, server: &str, _panel: crate::auth_panel::AuthPanelHandle) -> AuthFuture {
    let error = anyhow::anyhow!("Unknown MCP integration: {server}");
    Box::pin(async move { Err(error) })
  }

  fn paste_token(&self, server: &str, _panel: crate::auth_panel::AuthPanelHandle) -> AuthFuture {
    let error = anyhow::anyhow!("Unknown MCP integration: {server}");
    Box::pin(async move { Err(error) })
  }

  fn logout(&self, _server: &str) -> AuthFuture {
    Box::pin(async move { Err(anyhow::anyhow!("boom")) })
  }
}

#[tokio::test]
async fn login_and_logout_dispatch_with_ts_wording() {
  let log = Arc::new(Mutex::new(Vec::new()));
  let auth = ScriptedAuth {
    log: Arc::clone(&log),
  };
  assert_eq!(
    run_mcp_auth_command(&auth, "login linear", panel()).await,
    "Connected linear."
  );
  assert_eq!(
    run_mcp_auth_command(&auth, "logout notion", panel()).await,
    "Disconnected notion."
  );
  assert_eq!(
    log.lock().unwrap().clone(),
    vec![
      ("login".to_string(), "linear".to_string()),
      ("logout".to_string(), "notion".to_string()),
    ]
  );
  // TS usage wording: missing server, extra args, unknown subcommand.
  assert_eq!(
    run_mcp_auth_command(&auth, "login", panel()).await,
    "Usage: /mcp login <name> (e.g. /mcp login linear)"
  );
  assert_eq!(
    run_mcp_auth_command(&auth, "login a b", panel()).await,
    "Usage: /mcp login <name> (e.g. /mcp login linear)"
  );
  assert_eq!(
    run_mcp_auth_command(&auth, "logout", panel()).await,
    "Usage: /mcp logout <name>"
  );
  assert_eq!(
    run_mcp_auth_command(&auth, "", panel()).await,
    "Usage: /mcp login <name> | /mcp paste <name> | /mcp logout <name>"
  );
  assert_eq!(
    run_mcp_auth_command(&auth, "add http://x", panel()).await,
    "Usage: /mcp login <name> | /mcp paste <name> | /mcp logout <name>"
  );
  // Errors surface with their chain.
  assert_eq!(
    run_mcp_auth_command(&FailingAuth, "login nope", panel()).await,
    "Unknown MCP integration: nope"
  );
}
