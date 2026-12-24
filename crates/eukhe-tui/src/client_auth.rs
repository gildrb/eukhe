use std::pin::Pin;
use std::sync::Arc;

pub type AuthFuture = Pin<Box<dyn std::future::Future<Output = anyhow::Result<String>> + Send>>;

pub trait ClientAuthCommands: Send + Sync {
  fn login(&self, server: &str, panel: crate::auth_panel::AuthPanelHandle) -> AuthFuture;
  fn paste_token(&self, server: &str, panel: crate::auth_panel::AuthPanelHandle) -> AuthFuture;
  fn logout(&self, server: &str) -> AuthFuture;
}

#[derive(Clone)]
pub struct ClientAuthCommandsHandle(pub Arc<dyn ClientAuthCommands>);

impl std::fmt::Debug for ClientAuthCommandsHandle {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    f.debug_struct("ClientAuthCommandsHandle").finish()
  }
}

pub async fn run_mcp_auth_command(
  auth: &dyn ClientAuthCommands,
  args: &str,
  panel: crate::auth_panel::AuthPanelHandle,
) -> String {
  let parts: Vec<&str> = args.split_whitespace().collect();
  let sub = parts.first().copied();
  let server = parts.get(1).copied();
  match (sub, server, parts.len() == 2) {
    (Some("login"), Some(server), true) => match auth.login(server, panel).await {
      Ok(status) => status,
      Err(error) => format!("{error:#}"),
    },
    (Some("paste"), Some(server), true) => match auth.paste_token(server, panel).await {
      Ok(status) => status,
      Err(error) => format!("{error:#}"),
    },
    (Some("logout"), Some(server), true) => match auth.logout(server).await {
      Ok(status) => status,
      Err(error) => format!("{error:#}"),
    },
    (Some("login"), _, false) | (Some("login"), None, true) => {
      "Usage: /mcp login <name> (e.g. /mcp login linear)".to_string()
    }
    (Some("paste"), _, false) | (Some("paste"), None, true) => {
      "Usage: /mcp paste <name> (a requires-setup token service)".to_string()
    }
    (Some("logout"), _, false) | (Some("logout"), None, true) => {
      "Usage: /mcp logout <name>".to_string()
    }
    _ => "Usage: /mcp login <name> | /mcp paste <name> | /mcp logout <name>".to_string(),
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use std::sync::Mutex;

  fn panel() -> crate::auth_panel::AuthPanelHandle {
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    crate::auth_panel::AuthPanelHandle::new(tx)
  }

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
    assert_eq!(
      run_mcp_auth_command(&FailingAuth, "login nope", panel()).await,
      "Unknown MCP integration: nope"
    );
  }
}
