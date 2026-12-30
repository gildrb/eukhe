use std::path::{Path, PathBuf};

use eukhe_core::providers::auth::{AuthCredential, AuthSource, AuthStatus};
use eukhe_core::providers::models::ModelRegistry;
use eukhe_tui::provider_auth::{
  AuthFlow, AuthStatusIndicator, AuthStatusStyle, AuthType, ProviderAccountsFuture,
  ProviderAuthCommands, ProviderAuthFuture, ProviderAuthOutcome, ProviderRow, ProviderRowsFuture,
  ProviderWarningFuture,
};
use serde_json::Value;

const SUBSCRIPTION_PROVIDERS: [(&str, &str); 4] = [
  ("anthropic", "Anthropic (Claude Pro/Max)"),
  ("github-copilot", "GitHub Copilot"),
  ("openai-codex", "ChatGPT Plus/Pro (Codex Subscription)"),
  ("xai", "xAI (Grok)"),
];

const BUILT_IN_PROVIDER_DISPLAY_NAMES: &[(&str, &str)] = &[
  ("anthropic", "Anthropic"),
  ("amazon-bedrock", "Amazon Bedrock"),
  ("azure-openai-responses", "Azure OpenAI Responses"),
  ("cerebras", "Cerebras"),
  ("cloudflare-ai-gateway", "Cloudflare AI Gateway"),
  ("cloudflare-workers-ai", "Cloudflare Workers AI"),
  ("deepseek", "DeepSeek"),
  ("fireworks", "Fireworks"),
  ("google", "Google Gemini"),
  ("google-vertex", "Google Vertex AI"),
  ("groq", "Groq"),
  ("huggingface", "Hugging Face"),
  ("kimi-coding", "Kimi For Coding"),
  ("mistral", "Mistral"),
  ("minimax", "MiniMax"),
  ("minimax-cn", "MiniMax (China)"),
  ("moonshotai", "Moonshot AI"),
  ("moonshotai-cn", "Moonshot AI (China)"),
  ("opencode", "OpenCode Zen"),
  ("opencode-go", "OpenCode Go"),
  ("openai", "OpenAI"),
  ("openrouter", "OpenRouter"),
  ("stencil", "Stencil"),
  ("vercel-ai-gateway", "Vercel AI Gateway"),
  ("xai", "xAI (Grok)"),
  ("zai", "ZAI"),
  ("xiaomi", "Xiaomi MiMo"),
  ("xiaomi-token-plan-cn", "Xiaomi MiMo Token Plan (China)"),
  (
    "xiaomi-token-plan-ams",
    "Xiaomi MiMo Token Plan (Amsterdam)",
  ),
  (
    "xiaomi-token-plan-sgp",
    "Xiaomi MiMo Token Plan (Singapore)",
  ),
];

fn display_name(provider_id: &str) -> String {
  BUILT_IN_PROVIDER_DISPLAY_NAMES
    .iter()
    .find(|(id, _)| *id == provider_id)
    .map_or_else(|| provider_id.to_string(), |(_, name)| name.to_string())
}

fn is_api_key_login_provider(
  provider_id: &str,
  built_in_provider_ids: &std::collections::HashSet<&str>,
) -> bool {
  BUILT_IN_PROVIDER_DISPLAY_NAMES
    .iter()
    .any(|(id, _)| *id == provider_id)
    || !built_in_provider_ids.contains(provider_id)
}

fn status_indicator(
  credential: Option<&AuthCredential>,
  status: &AuthStatus,
  auth_type: AuthType,
) -> Option<AuthStatusIndicator> {
  if status.source == Some(AuthSource::Stale) {
    return Some(AuthStatusIndicator {
      style: AuthStatusStyle::Warning,
      label: status
        .label
        .clone()
        .unwrap_or_else(|| "expired".to_string()),
    });
  }
  if let Some(source) = status.source.filter(|source| *source != AuthSource::Stored) {
    return match auth_type {
      AuthType::ApiKey => Some(AuthStatusIndicator {
        style: AuthStatusStyle::Success,
        label: api_key_source_label(source, status.label.as_deref()),
      }),
      AuthType::Oauth => Some(AuthStatusIndicator {
        style: AuthStatusStyle::Muted,
        label: "unconfigured".to_string(),
      }),
    };
  }
  if let Some(credential) = credential {
    let credential_type = match credential {
      AuthCredential::ApiKey { .. } | AuthCredential::McpStaticToken { .. } => AuthType::ApiKey,
      AuthCredential::Oauth { .. } => AuthType::Oauth,
    };
    return Some(if credential_type == auth_type {
      AuthStatusIndicator {
        style: AuthStatusStyle::Success,
        label: "configured".to_string(),
      }
    } else {
      AuthStatusIndicator {
        style: AuthStatusStyle::Warning,
        label: match credential_type {
          AuthType::Oauth => "subscription configured".to_string(),
          AuthType::ApiKey => "API key configured".to_string(),
        },
      }
    });
  }
  if auth_type != AuthType::ApiKey {
    return Some(AuthStatusIndicator {
      style: AuthStatusStyle::Muted,
      label: "unconfigured".to_string(),
    });
  }
  None
}

fn api_key_source_label(source: AuthSource, label: Option<&str>) -> String {
  match source {
    AuthSource::Environment => {
      format!("env: {}", label.unwrap_or("API key"))
    }
    AuthSource::Runtime => "runtime API key".to_string(),
    AuthSource::Fallback => "custom API key".to_string(),
    AuthSource::ModelsJsonKey => "key in models.json".to_string(),
    AuthSource::ModelsJsonCommand => "command in models.json".to_string(),
    AuthSource::Stored | AuthSource::Stale => "unconfigured".to_string(),
  }
}

fn ts_row_order(a: &ProviderRow, b: &ProviderRow) -> std::cmp::Ordering {
  if a.auth_type != b.auth_type {
    return if a.auth_type == AuthType::Oauth {
      std::cmp::Ordering::Less
    } else {
      std::cmp::Ordering::Greater
    };
  }
  a.name.cmp(&b.name)
}

const ANTHROPIC_SUBSCRIPTION_AUTH_WARNING: &str = "Anthropic subscription auth is active. Usage draws from your plan limits, but Eukhe identifies as Claude Code and this may violate Anthropic's terms -- your account can be restricted or banned. An Anthropic API key avoids the risk. Manage usage at https://claude.ai/settings/usage.";

#[derive(Clone)]
pub struct ProviderAuth {
  cwd: PathBuf,
  agent_dir: PathBuf,
}

impl ProviderAuth {
  pub fn new(cwd: impl Into<PathBuf>, agent_dir: impl Into<PathBuf>) -> Self {
    ProviderAuth {
      cwd: cwd.into(),
      agent_dir: agent_dir.into(),
    }
  }

  fn auth_storage(&self) -> eukhe_core::providers::auth::AuthStorage {
    eukhe_core::providers::auth::AuthStorage::create(&self.agent_dir)
  }

  fn credential_status(&self, provider_id: &str) -> (Option<AuthCredential>, AuthStatus) {
    let auth = self.auth_storage();
    let credential = auth.get_all().credential(provider_id);
    let status = auth.get_auth_status(provider_id);
    (credential, status)
  }

  fn anthropic_subscription_warning_blocking(&self) -> Option<&'static str> {
    let mut auth = self.auth_storage();
    if let Some(credential) = auth.get_all().credential("anthropic") {
      if matches!(credential, AuthCredential::Oauth { .. }) {
        return Some(ANTHROPIC_SUBSCRIPTION_AUTH_WARNING);
      }
    }
    auth
      .get_api_key("anthropic")
      .is_some_and(|key| key.starts_with("sk-ant-oat"))
      .then_some(ANTHROPIC_SUBSCRIPTION_AUTH_WARNING)
  }
}

impl ProviderAuthCommands for ProviderAuth {
  fn login_options(&self) -> ProviderRowsFuture {
    let provider = self.clone();
    Box::pin(async move {
      tokio::task::spawn_blocking(move || provider.login_rows_blocking())
        .await
        .expect("the row build task ran")
    })
  }

  fn logout_options(&self) -> ProviderRowsFuture {
    let provider = self.clone();
    Box::pin(async move {
      tokio::task::spawn_blocking(move || provider.logout_rows_blocking())
        .await
        .expect("the row build task ran")
    })
  }

  fn login(&self, provider: &ProviderRow, api_key: Option<&str>) -> ProviderAuthFuture {
    let provider_row = provider.clone();
    let agent_dir = self.agent_dir.clone();
    let api_key = api_key.map(str::to_string);
    Box::pin(async move {
      tokio::task::spawn_blocking(move || login_blocking(&provider_row, &agent_dir, api_key))
        .await
        .expect("the login task ran")
    })
  }

  fn login_on_panel(
    &self,
    provider: &ProviderRow,
    panel: eukhe_tui::auth_panel::AuthPanelHandle,
  ) -> ProviderAuthFuture {
    let provider_row = provider.clone();
    let cwd = self.cwd.clone();
    let agent_dir = self.agent_dir.clone();
    Box::pin(async move {
      tokio::task::spawn_blocking(move || {
        login_blocking_on_panel(&provider_row, cwd, agent_dir, panel)
      })
      .await
      .expect("the login task ran")
    })
  }

  fn anthropic_subscription_warning(&self) -> ProviderWarningFuture {
    let provider = self.clone();
    Box::pin(async move {
      let lookup =
        tokio::task::spawn_blocking(move || provider.anthropic_subscription_warning_blocking());
      if let Ok(joined) = tokio::time::timeout(std::time::Duration::from_secs(10), lookup).await {
        joined.unwrap_or(None)
      } else {
        None
      }
    })
  }

  fn logout(&self, provider: &str, account: Option<&str>) -> ProviderAuthFuture {
    let agent_dir = self.agent_dir.clone();
    let provider = provider.to_owned();
    let account = account.map(str::to_owned);
    Box::pin(async move {
      tokio::task::spawn_blocking(move || {
        crate::provider_accounts::logout(&agent_dir, &provider, account.as_deref())
      })
      .await
      .expect("the logout task ran")
    })
  }

  fn accounts(&self) -> ProviderAccountsFuture {
    let auth = self.clone();
    Box::pin(async move {
      tokio::task::spawn_blocking(move || {
        crate::provider_accounts::listing(
          &crate::provider_accounts::stored_accounts(&auth.auth_storage()),
          crate::util_time::now_ms(),
          &eukhe_daemon::limits_text::local_clock,
        )
      })
      .await
      .expect("the account listing task ran")
    })
  }
}

impl ProviderAuth {
  pub(crate) fn login_rows_blocking(self) -> Vec<ProviderRow> {
    let provider = self;
    {
      let mut rows: Vec<ProviderRow> = Vec::new();

      for (id, name) in SUBSCRIPTION_PROVIDERS {
        let (credential, status) = provider.credential_status(id);
        rows.push(ProviderRow {
          id: id.to_string(),
          name: name.to_string(),
          auth_type: AuthType::Oauth,
          status: status_indicator(credential.as_ref(), &status, AuthType::Oauth),
          flow: AuthFlow::TerminalFlow,
          configured: status.configured,
          available: true,
          account: None,
        });
      }

      let registry = ModelRegistry::create(
        provider.auth_storage(),
        provider.agent_dir.join("models.json"),
      );
      let built_in_provider_ids: std::collections::HashSet<&str> =
        eukhe_models::transports::compiled_provider_ids()
          .into_iter()
          .collect();
      let mut providers: Vec<&str> = registry
        .get_all()
        .map(|model| model.provider.as_str())
        .collect();
      providers.sort_unstable();
      providers.dedup();
      for provider_id in providers {
        if !is_api_key_login_provider(provider_id, &built_in_provider_ids) {
          continue;
        }
        let (credential, status) = provider.credential_status(provider_id);
        rows.push(ProviderRow {
          status: status_indicator(credential.as_ref(), &status, AuthType::ApiKey),
          id: provider_id.to_owned(),
          name: display_name(provider_id),
          auth_type: AuthType::ApiKey,
          flow: AuthFlow::ApiKeyPrompt,
          configured: status.configured,
          available: true,
          account: None,
        });
      }

      rows.sort_by(|a, b| {
        let configured = |row: &ProviderRow| {
          matches!(
            row.status.as_ref().map(|status| status.style),
            Some(AuthStatusStyle::Success)
          )
        };
        configured(b).cmp(&configured(a)).then(ts_row_order(a, b))
      });
      rows
    }
  }

  fn logout_rows_blocking(self) -> Vec<ProviderRow> {
    let auth = self.auth_storage();
    let data = auth.get_all();
    let mut groups: Vec<(String, Vec<ProviderRow>)> = auth
      .list()
      .into_iter()
      .map(|provider_id| {
        if let Some(server) = provider_id.strip_prefix("mcp:") {
          let row = data
            .get(&provider_id)
            .and_then(Value::as_object)
            .map(|credential| stored_row(&provider_id, server.to_owned(), credential, None));
          (server.to_owned(), row.into_iter().collect())
        } else {
          let name = display_name(&provider_id);
          let rows = data
            .accounts(&provider_id)
            .iter()
            .enumerate()
            .map(|(at, account)| {
              let label = account.label(at + 1);
              let selector = if account.identity.is_empty() {
                (at + 1).to_string()
              } else {
                account.identity.clone()
              };
              stored_row(
                &provider_id,
                format!("{name}: {label}"),
                &account.credential,
                Some(selector),
              )
            })
            .collect();
          (name, rows)
        }
      })
      .collect();
    groups.sort_by(|(left, _), (right, _)| left.cmp(right));
    groups.into_iter().flat_map(|(_, rows)| rows).collect()
  }
}

fn stored_row(
  provider_id: &str,
  name: String,
  credential: &serde_json::Map<String, Value>,
  account: Option<String>,
) -> ProviderRow {
  let auth_type = if credential.get("type").and_then(Value::as_str) == Some("oauth") {
    AuthType::Oauth
  } else {
    AuthType::ApiKey
  };
  ProviderRow {
    id: provider_id.to_owned(),
    name,
    auth_type,
    status: Some(AuthStatusIndicator {
      style: AuthStatusStyle::Success,
      label: "configured".to_string(),
    }),
    flow: AuthFlow::TerminalFlow,
    configured: true,
    available: true,
    account,
  }
}

pub(crate) fn login_blocking(
  provider_row: &ProviderRow,
  agent_dir: &Path,
  api_key: Option<String>,
) -> ProviderAuthOutcome {
  if provider_row.auth_type == AuthType::Oauth {
    return ProviderAuthOutcome::Cancelled;
  }
  let Some(api_key) = api_key.filter(|key| !key.is_empty()) else {
    return ProviderAuthOutcome::Error(format!(
      "Failed to save API key for {}: API key cannot be empty.",
      provider_row.name
    ));
  };
  let mut auth = eukhe_core::providers::auth::AuthStorage::create(agent_dir);
  let account = match auth.add_account(
    &provider_row.id,
    AuthCredential::ApiKey { key: api_key },
    "",
  ) {
    Ok(account) => account,
    Err(error) => {
      return ProviderAuthOutcome::Error(format!("could not save the API key: {error}"));
    }
  };
  ProviderAuthOutcome::Status(format!(
    "Saved API key for {} as {account}. Credentials saved to {}",
    provider_row.name,
    agent_dir.join("auth.json").display()
  ))
}

fn login_blocking_on_panel(
  provider_row: &ProviderRow,
  cwd: PathBuf,
  agent_dir: PathBuf,
  panel: eukhe_tui::auth_panel::AuthPanelHandle,
) -> ProviderAuthOutcome {
  if let Some(server) = provider_row.id.strip_prefix("mcp:") {
    let auth = crate::mcp_login::TerminalMcpAuth::new(cwd, agent_dir);
    let outcome = crate::public_command::current_thread_runtime().map_or_else(
      |error: std::io::Error| format!("login failed: {error}"),
      |runtime| {
        runtime.block_on(eukhe_tui::client_auth::run_mcp_auth_command(
          &auth,
          &format!("login {server}"),
          panel,
        ))
      },
    );
    return if outcome.starts_with("Usage:") {
      ProviderAuthOutcome::Error(outcome)
    } else {
      ProviderAuthOutcome::Status(outcome)
    };
  }
  if let Some(flow) = eukhe_core::providers::auth::subscription_oauth_flow(&provider_row.id) {
    return crate::public_command::current_thread_runtime().map_or_else(
      |error: std::io::Error| {
        ProviderAuthOutcome::Error(format!("Failed to login to {}: {error}", provider_row.name))
      },
      |runtime| {
        runtime.block_on(crate::subscription_login::run_subscription_login(
          &agent_dir,
          &provider_row.id,
          &provider_row.name,
          flow.as_ref(),
          &crate::subscription_login::LoginSurface::new(panel),
        ))
      },
    );
  }
  ProviderAuthOutcome::Cancelled
}

#[cfg(test)]
mod tests;
