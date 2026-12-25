use std::pin::Pin;
use std::sync::Arc;

/// The boxed-future shape of [`ClientAuthCommands`] methods (the same
/// contract the eukhe-core login UI uses for dyn dispatch across crates).
pub type AuthFuture = Pin<Box<dyn std::future::Future<Output = anyhow::Result<String>> + Send>>;

/// `/mcp login` and `/mcp logout`, implemented by the composition root.
pub trait ClientAuthCommands: Send + Sync {
  /// Run one interactive MCP OAuth login (browser plus paste fallback)
  /// against the inline auth panel (the flow's progress, URL block,
  /// and prompts render there). Resolves with the status line to show
  /// (TS: `Connected <name>.`) or the error to surface.
  fn login(&self, server: &str, panel: crate::auth_panel::AuthPanelHandle) -> AuthFuture;
  /// The inline paste panel's client surface: prompt (masked, TS
  /// `McpTokenPastePanelComponent`) for one pasted static token, store
  /// it bound to the service endpoint, and verify. Resolves with the
  /// status line (TS: `Connected <name>.`).
  fn paste_token(&self, server: &str, panel: crate::auth_panel::AuthPanelHandle) -> AuthFuture;
  /// Remove a stored MCP credential. Resolves with the status line
  /// (TS: `<name> is not connected.` / `Disconnected <name>.`).
  fn logout(&self, server: &str) -> AuthFuture;
}

/// The handle the interactive options carry (a manual `Debug`: the hook
/// is opaque to the options printer).
#[derive(Clone)]
pub struct ClientAuthCommandsHandle(pub Arc<dyn ClientAuthCommands>);

impl std::fmt::Debug for ClientAuthCommandsHandle {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    f.debug_struct("ClientAuthCommandsHandle").finish()
  }
}

/// Run `/mcp login` / `/mcp paste` / `/mcp logout` against the hook and
/// return the note line to show (status, surfaced error, or the TS usage
/// wording). Argument shapes and wording follow the TS interactive
/// client's `handleMcpCommand` login/logout branches. The login and paste
/// flows drive the inline auth `panel` (the TUI mounts it before spawning
/// the flow).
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
