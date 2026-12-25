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
    (Some("login"), Some(server), true) => {
      (auth.login(server, panel).await).unwrap_or_else(|error| format!("{error:#}"))
    }
    (Some("paste"), Some(server), true) => {
      (auth.paste_token(server, panel).await).unwrap_or_else(|error| format!("{error:#}"))
    }
    (Some("logout"), Some(server), true) => {
      (auth.logout(server).await).unwrap_or_else(|error| format!("{error:#}"))
    }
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
#[path = "client_auth_tests.rs"]
mod tests;
