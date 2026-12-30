use std::path::PathBuf;
use std::pin::Pin;

use anyhow::{anyhow, Context, Result};

use eukhe_core::providers::auth::AuthStorage;
use eukhe_core::providers::mcp::{
  McpLoginUi, McpManager, McpManagerOptions, OAuthHttp, ReqwestOAuthHttp,
};
use eukhe_tui::auth_panel::{PastePromptTone, PasteStyle};
use eukhe_tui::client_auth::{AuthFuture, ClientAuthCommands};

pub(crate) fn cli_mcp_manager(cwd: &std::path::Path, agent_dir: &std::path::Path) -> McpManager {
  let user_cwd = cwd.to_path_buf();
  let user_agent_dir = agent_dir.to_path_buf();
  let catalog_cwd = cwd.to_path_buf();
  let catalog_agent_dir = agent_dir.to_path_buf();
  McpManager::new(McpManagerOptions {
    auth_storage: AuthStorage::create_with_oauth(
      agent_dir,
      std::sync::Arc::new(eukhe_core::providers::mcp::McpOAuth::new()),
    ),
    get_user_servers: Box::new(move || {
      let settings =
        eukhe_core::resources::settings::SettingsManager::create(&user_cwd, &user_agent_dir);
      let (servers, diagnostics) =
        eukhe_core::providers::mcp::parse_user_servers(&settings.get_mcp_servers());
      for diagnostic in diagnostics {
        tracing::warn!(%diagnostic, "MCP server entry not used");
      }
      Some(servers)
    }),
    agent_dir: Some(agent_dir.to_path_buf()),
    get_catalog_sources: Some(Box::new(move || {
      let settings =
        eukhe_core::resources::settings::SettingsManager::create(&catalog_cwd, &catalog_agent_dir);
      settings.get_mcp_catalog_sources()
    })),
    probe_override: None,
  })
}

#[derive(Clone)]
pub struct TerminalMcpAuth {
  cwd: PathBuf,
  agent_dir: PathBuf,
}

impl TerminalMcpAuth {
  pub fn new(cwd: impl Into<PathBuf>, agent_dir: impl Into<PathBuf>) -> Self {
    TerminalMcpAuth {
      cwd: cwd.into(),
      agent_dir: agent_dir.into(),
    }
  }

  fn manager(&self) -> McpManager {
    cli_mcp_manager(&self.cwd, &self.agent_dir)
  }

  async fn login_with(
    &self,
    server: &str,
    ui: &dyn McpLoginUi,
    http: &dyn OAuthHttp,
  ) -> Result<String> {
    let context = self.manager().login_context(server)?;
    context.run(ui, http).await?;
    Ok(format!(
      "Connected {server}. Its skill activates in new sessions (/new)."
    ))
  }

  async fn login_inner(
    &self,
    server: &str,
    panel: eukhe_tui::auth_panel::AuthPanelHandle,
  ) -> Result<String> {
    let ui = PanelMcpLoginUi { panel };
    self.login_with(server, &ui, &ReqwestOAuthHttp::new()).await
  }

  async fn paste_inner(
    &self,
    server: &str,
    panel: eukhe_tui::auth_panel::AuthPanelHandle,
  ) -> Result<String> {
    let manager = self.manager();
    let Some(service) = manager.service_descriptor(server) else {
      return Err(::core::convert::Into::into(anyhow!(
        "{server} is not a resolved MCP service."
      )));
    };
    let Some(pasted) = eukhe_core::providers::mcp::mcp_paste_credential(service) else {
      return Err(::core::convert::Into::into({
        anyhow!("{server} does not collect a single credential; it is not pasteable.")
      }));
    };
    let prompt =
      eukhe_core::providers::mcp::mcp_credential_field_prompt_label(service, &pasted.field);
    let Some(token) = panel
      .paste_prompt(
        &format!("Paste the {prompt} for {server}:"),
        PastePromptTone::Text,
        PasteStyle::Masked,
      )
      .await
      .filter(|line| !line.is_empty())
    else {
      return Err(::core::convert::Into::into(anyhow!("Paste cancelled")));
    };
    let inputs = manager
      .paste_install_inputs(server)
      .map_err(|message| anyhow!("{message}"))?;
    let outcome = eukhe_core::providers::mcp::install_static_token(inputs, &token)
      .await
      .map_err(|message| anyhow!("{message}"))?;
    if outcome.verified {
      Ok(format!("Connected {server}."))
    } else {
      Ok(format!(
        "Saved the token for {server}; verification pending{}.",
        outcome.error.map_or_default(|error| format!(" ({error})"))
      ))
    }
  }

  fn logout_inner(&self, server: &str) -> Result<String> {
    let provider = format!("mcp:{server}");
    let mut auth = AuthStorage::create(&self.agent_dir);
    if let Some(error) = auth.load_error() {
      return Err(anyhow!("{error}")).context("could not load the stored credentials");
    }
    if auth.get_all().get(&provider).is_none() {
      return Ok(format!("{server} is not connected."));
    }
    auth
      .logout(&provider)
      .context("could not remove the stored credential")?;
    Ok(format!(
      "Disconnected {server}. Its skill deactivates in new sessions (/new)."
    ))
  }
}

impl ClientAuthCommands for TerminalMcpAuth {
  fn login(&self, server: &str, panel: eukhe_tui::auth_panel::AuthPanelHandle) -> AuthFuture {
    let (auth, server) = (self.clone(), server.to_string());
    Box::pin(async move { auth.login_inner(&server, panel).await })
  }

  fn paste_token(&self, server: &str, panel: eukhe_tui::auth_panel::AuthPanelHandle) -> AuthFuture {
    let (auth, server) = (self.clone(), server.to_string());
    Box::pin(async move { auth.paste_inner(&server, panel).await })
  }

  fn logout(&self, server: &str) -> AuthFuture {
    let (auth, server) = (self.clone(), server.to_string());
    Box::pin(async move { auth.logout_inner(&server) })
  }
}

struct PanelMcpLoginUi {
  panel: eukhe_tui::auth_panel::AuthPanelHandle,
}

impl McpLoginUi for PanelMcpLoginUi {
  fn on_progress(&self, message: &str) {
    self.panel.progress(message);
  }

  fn on_auth(&self, url: &str, instructions: &str) {
    self.panel.auth_url(url, Some(instructions));
    eukhe_platform::browser::open_in_browser(url);
  }

  fn on_prompt(
    &self,
    message: &str,
    placeholder: &str,
  ) -> Pin<Box<dyn std::future::Future<Output = Result<String>> + Send>> {
    let panel = self.panel.clone();
    let message = format!("{message} (e.g. {placeholder})");
    Box::pin(async move {
      panel
        .paste_prompt(&message, PastePromptTone::Text, PasteStyle::Visible)
        .await
        .filter(|line| !line.is_empty())
        .ok_or_else(|| anyhow!("Login cancelled"))
    })
  }

  fn on_manual_code_input(
    &self,
  ) -> Option<Pin<Box<dyn std::future::Future<Output = Option<String>> + Send>>> {
    let panel = self.panel.clone();
    Some(Box::pin(async move {
      panel
        .paste_prompt(
          "Paste the redirect URL below, or complete login in the browser:",
          PastePromptTone::Muted,
          PasteStyle::Visible,
        )
        .await
    }))
  }

  fn on_input_rejected(&self, reason: &str) {
    self.panel.notice(reason);
  }
}

#[cfg(test)]
#[path = "mcp_login_tests.rs"]
mod tests;
