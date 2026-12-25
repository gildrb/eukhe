use std::future::Future;
use std::pin::{pin, Pin};

use crate::auth::redirect_input::{exchange_retry_notice, parse_redirect_input};
use anyhow::{anyhow, bail, Result};

use crate::auth::types::AuthCredential;

use super::oauth_callback::{
  redirect_uri_for, CallbackResult, CallbackServer, CALLBACK_PORT_BASE, CALLBACK_PORT_COUNT,
};
use super::oauth_discovery::{
  canonical_resource, discover, exchange_token, generate_pkce, random_state, register_client,
  validated_https_url, TokenResponse, TOKEN_EXPIRY_BUFFER_MS,
};
use super::oauth_http::OAuthHttp;
use url::Url;

/// One MCP server's OAuth setup: builtin catalog entries and `--oauth`
/// user servers both reduce to this.
#[derive(Debug, Clone, PartialEq)]
pub struct McpOAuthConfig {
  /// MCP server name; the credential lands under `mcp:<server>`.
  pub server: String,
  /// Human-readable label for progress and error messages.
  pub label: String,
  /// The MCP resource URL discovery starts from.
  pub url: String,
  /// Pre-registered client id (servers without dynamic registration).
  pub client_id: Option<String>,
  /// Requested scopes; defaults to the server's advertised scopes.
  pub scopes: Option<String>,
}

/// The interactive surface a login drives (the TS `OAuthLoginCallbacks`).
pub trait McpLoginUi: Send + Sync {
  /// Narration for slow steps (discovery, registration, exchange).
  fn on_progress(&self, message: &str);
  /// The authorization URL to open in a browser, plus instructions.
  fn on_auth(&self, url: &str, instructions: &str);
  /// Ask the user for one line of input (the callback fallback when no
  /// manual-paste surface exists). An error means the login was
  /// cancelled or the surface went away.
  fn on_prompt(
    &self,
    message: &str,
    placeholder: &str,
  ) -> Pin<Box<dyn Future<Output = Result<String>> + Send>>;
  /// The manual-paste channel racing the browser callback: `None` when
  /// the surface offers none. Resolving `None` cancels the login. The
  /// flow asks again after a rejected paste or a failed exchange, so
  /// each call mounts a fresh paste field.
  fn on_manual_code_input(&self) -> Option<Pin<Box<dyn Future<Output = Option<String>> + Send>>>;
  /// A paste, a browser hit, or an exchange failed but the login goes
  /// on: show `reason` where the paste field is (re-)mounted. Only
  /// flows with a paste surface call it; the panel shows a warning row
  /// that clears on the next submit.
  fn on_input_rejected(&self, reason: &str);
}

/// Wall-clock milliseconds since the epoch (the `expires` convention).
fn now_ms() -> i64 {
  std::time::SystemTime::now()
    .duration_since(std::time::UNIX_EPOCH)
    .map_or(i64::MAX, |elapsed| elapsed.as_millis() as i64)
}

/// Build the credential the flow persists. A missing `expires_in` defaults
/// to one hour; some servers omit `refresh_token` on refresh, so the prior
/// one is kept.
fn to_credentials(
  token: TokenResponse,
  token_endpoint: &str,
  client_id: &str,
  endpoint: Option<&str>,
  resource: Option<&str>,
  issuer: Option<&str>,
  previous_refresh: Option<&str>,
) -> AuthCredential {
  AuthCredential::Oauth {
    access: token.access_token,
    refresh: token
      .refresh_token
      .or_else(|| previous_refresh.map(str::to_string)),
    expires: now_ms()
      + token
        .expires_in
        .map_or(3600 * 1000, |seconds| seconds * 1000)
      - TOKEN_EXPIRY_BUFFER_MS,
    account_id: None,
    endpoint: endpoint.map(str::to_string),
    token_endpoint: Some(token_endpoint.to_string()),
    client_id: (!client_id.is_empty()).then(|| client_id.to_string()),
    resource: resource.map(str::to_string),
    issuer: issuer.map(str::to_string),
    enterprise_url: None,
  }
}

/// The authorization URL a login opens: the PKCE challenge, the CSRF state,
/// the callback redirect, the scopes, and the resource indicator.
fn authorization_url(endpoint: &str, params: &[(String, String)]) -> Result<String> {
  let mut url = Url::parse(endpoint).map_err(|_| anyhow!("Authorization endpoint is invalid"))?;
  url.query_pairs_mut().extend_pairs(
    params
      .iter()
      .map(|(name, value)| (name.as_str(), value.as_str())),
  );
  Ok(url.to_string())
}

/// Append a query or form parameter whose value is present.
fn push_present_param(params: &mut Vec<(String, String)>, name: &str, value: Option<&str>) {
  if let Some(value) = value {
    params.push((name.to_string(), value.to_string()));
  }
}

/// Append a query or form parameter whose value is non-empty.
fn push_nonempty_param(params: &mut Vec<(String, String)>, name: &str, value: &str) {
  if !value.is_empty() {
    params.push((name.to_string(), value.to_string()));
  }
}

/// Run one interactive login for a server; the returned credential is
/// ready to persist under `mcp:<server>`.
///
/// # Errors
///
/// Returns an error when the discovery document cannot be fetched, the
/// server supports neither dynamic client registration nor a configured
/// client id, client registration fails, the authorization URL cannot be
/// built, or the paste is cancelled; without a paste surface also when no
/// callback port binds, the browser hit or prompt answer is rejected, or
/// the token exchange fails.
pub async fn mcp_login(
  http: &dyn OAuthHttp,
  config: &McpOAuthConfig,
  ui: &dyn McpLoginUi,
) -> Result<AuthCredential> {
  let discovery = discover(http, &config.url).await?;
  ui.on_progress(&format!(
    "Discovered {}",
    discovery
      .issuer
      .as_deref()
      .unwrap_or(discovery.metadata.issuer.as_str())
  ));

  let client_id = if let Some(client_id) = &config.client_id {
    client_id.clone()
  } else {
    let Some(registration_endpoint) = &discovery.metadata.registration_endpoint else {
      bail!(
        "{} does not support dynamic client registration and no clientId was \
                     configured. Set a pre-registered client id for this server.",
        config.label
      );
    };
    ui.on_progress("Registering OAuth client...");
    register_client(http, registration_endpoint, &config.label).await?
  };

  let (verifier, challenge) = generate_pkce();
  // `state` is independent of the PKCE verifier: the verifier is the
  // token-exchange secret, `state` is echoed on the redirect URL.
  let state = random_state();
  let callback = CallbackServer::start(&config.label, &state).await;
  // Every candidate is registered: with all ports busy the browser
  // still lands on the first one, whose address the user pastes.
  let redirect_uri = callback.as_ref().map_or_else(
    |_| redirect_uri_for(CALLBACK_PORT_BASE),
    CallbackServer::redirect_uri,
  );

  let scope = config
    .scopes
    .clone()
    .or_else(|| {
      discovery
        .metadata
        .scopes_supported
        .as_ref()
        .map(|scopes| scopes.join(" "))
    })
    .unwrap_or_default();
  let mut auth_params: Vec<(String, String)> = vec![
    ("client_id".to_string(), client_id.clone()),
    ("response_type".to_string(), "code".to_string()),
    ("redirect_uri".to_string(), redirect_uri.clone()),
    ("code_challenge".to_string(), challenge),
    ("code_challenge_method".to_string(), "S256".to_string()),
    ("state".to_string(), state.clone()),
  ];
  push_nonempty_param(&mut auth_params, "scope", &scope);
  push_present_param(&mut auth_params, "resource", discovery.resource.as_deref());
  let auth_url = authorization_url(&discovery.metadata.authorization_endpoint, &auth_params)?;
  ui.on_auth(
    &auth_url,
    "Complete login in your browser. On another machine, the browser ends on a localhost \
         page that fails to load: copy that page's full address and paste it below.",
  );

  // Race the local callback server against a manual paste (a browser on
  // another machine); whichever settles a valid code first wins.
  let mut manual = ui.on_manual_code_input();
  let paste_surface = manual.is_some();
  let (server, mut bind_error) = (callback).map_or_else(
    |error| {
      if paste_surface {
        ui.on_progress(&format!(
          "Ports {CALLBACK_PORT_BASE}-{} are busy, so the browser cannot hand the \
                     login back automatically: paste the address of the page your browser ends \
                     on. ({error:#})",
          CALLBACK_PORT_BASE + CALLBACK_PORT_COUNT - 1
        ));
      }
      (None, Some(error))
    },
    |server| (Some(server), None),
  );
  let wait_once = || async {
    if let Some(server) = server.as_ref() {
      server.wait_for_code().await
    } else {
      std::future::pending().await
    }
  };
  let mut wait = pin!(wait_once());
  let accept =
    |input: &str| parse_redirect_input(input).and_then(|pasted| pasted.verify_state(&state));
  loop {
    let code = loop {
      if server.is_none() && manual.is_none() {
        let input = ui
          .on_prompt(
            "Paste the authorization code or full redirect URL:",
            &redirect_uri,
          )
          .await
          .map_err(|prompt_error| bind_error.take().unwrap_or(prompt_error))?;
        break accept(&input)?;
      }
      let step = tokio::select! {
          settled = &mut wait => RaceStep::Callback(settled),
          answer = async {
              match manual.as_mut() {
                  Some(manual) => manual.await,
                  None => std::future::pending().await,
              }
          } => RaceStep::Paste(answer),
      };
      match step {
        // The wait re-arms for the next browser hit either way.
        RaceStep::Callback(Ok(code)) => {
          wait.set(wait_once());
          break code;
        }
        RaceStep::Callback(Err(rejected)) => {
          wait.set(wait_once());
          if !paste_surface {
            return Err(rejected.into());
          }
          // The pending paste field stays; the notice says why
          // the browser did not finish the login.
          ui.on_input_rejected(&rejected.to_string());
        }
        RaceStep::Paste(None) => bail!("Login cancelled"),
        RaceStep::Paste(Some(input)) => match accept(&input) {
          Ok(accepted) => break accepted,
          Err(rejected) => {
            ui.on_input_rejected(&rejected.to_string());
            manual = ui.on_manual_code_input();
          }
        },
      }
    };
    // The callback won: the pending paste prompt goes away.
    drop(manual.take());

    ui.on_progress("Exchanging authorization code for tokens...");
    let mut token_params: Vec<(String, String)> = vec![
      ("grant_type".to_string(), "authorization_code".to_string()),
      ("code".to_string(), code.code),
      ("redirect_uri".to_string(), redirect_uri.clone()),
      ("client_id".to_string(), client_id.clone()),
      ("code_verifier".to_string(), verifier.clone()),
    ];
    push_present_param(&mut token_params, "resource", discovery.resource.as_deref());
    match exchange_token(http, &discovery.metadata.token_endpoint, &token_params).await {
      Ok(token) => {
        return Ok(to_credentials(
          token,
          &discovery.metadata.token_endpoint,
          &client_id,
          Some(&config.url),
          discovery.resource.as_deref(),
          discovery.issuer.as_deref(),
          None,
        ));
      }
      Err(error) if paste_surface => {
        ui.on_input_rejected(&exchange_retry_notice(&format!("{error:#}")));
        manual = ui.on_manual_code_input();
      }
      Err(error) => return Err(error),
    }
  }
}

/// One step of the race: the browser callback or the paste answer.
enum RaceStep {
  Callback(CallbackResult),
  /// The paste answered: the input, or `None` when cancelled.
  Paste(Option<String>),
}

/// Refresh stored credentials. Every binding the login established must
/// still hold; anything drifted requires a fresh login.
///
/// # Errors
///
/// Returns an error when the stored credential is not OAuth, is no longer
/// bound to the same endpoint, resource, issuer, or token endpoint, carries
/// no refresh token, when discovery fails or changed modes, or when the
/// token exchange fails.
///
/// # Panics
///
/// The `expect` on the discovery resource is unreachable: the discovery-mode
/// check above it already rejects a mode mismatch.
pub async fn mcp_refresh_token(
  http: &dyn OAuthHttp,
  config: &McpOAuthConfig,
  credentials: &AuthCredential,
) -> Result<AuthCredential> {
  let AuthCredential::Oauth {
    refresh,
    endpoint,
    token_endpoint,
    client_id,
    resource,
    issuer,
    ..
  } = credentials
  else {
    bail!(
      "Stored credentials for {} are not OAuth; re-run /mcp login {}",
      config.label,
      config.server
    );
  };
  if endpoint.as_deref() != Some(config.url.as_str()) {
    bail!(
      "Stored OAuth credentials are not bound to {}; re-run /mcp login {}",
      config.url,
      config.server
    );
  }
  if let Some(stored_resource) = resource {
    let configured = canonical_resource(&validated_https_url(&config.url, "MCP endpoint")?);
    if stored_resource != &configured {
      bail!(
        "Stored OAuth credentials are not bound to {configured}; re-run /mcp login {}",
        config.server
      );
    }
  }
  let has_resource = resource.is_some();
  if has_resource != issuer.is_some() {
    bail!(
      "Stored OAuth credentials for {} have incomplete resource binding; re-run /mcp \
             login {}",
      config.label,
      config.server
    );
  }
  if let Some(issuer) = issuer {
    validated_https_url(issuer, "Stored authorization server issuer")?;
  }
  let Some(refresh_token) = refresh.as_deref().filter(|token| !token.is_empty()) else {
    bail!(
      "No refresh token stored for {}; re-run /mcp login {}",
      config.label,
      config.server
    );
  };

  let discovery = discover(http, &config.url).await?;
  if has_resource != discovery.resource.is_some() {
    bail!(
      "OAuth discovery mode changed for {}; re-run /mcp login {}",
      config.url,
      config.server
    );
  }
  if let Some(stored_resource) = resource {
    let current_resource = discovery
      .resource
      .as_deref()
      .expect("mode change rejected above");
    if stored_resource != current_resource || issuer.as_deref() != discovery.issuer.as_deref() {
      bail!(
        "Stored OAuth credentials do not match current protected-resource metadata \
                 for {}",
        config.url
      );
    }
  }
  let stored_token_endpoint = token_endpoint.as_deref();
  if stored_token_endpoint.is_some_and(|stored| stored != discovery.metadata.token_endpoint) {
    bail!(
      "Stored OAuth token endpoint does not match current authorization-server \
             metadata for {}",
      config.url
    );
  }
  let token_endpoint =
    stored_token_endpoint.map_or_else(|| discovery.metadata.token_endpoint.clone(), str::to_string);
  let client_id = client_id
    .clone()
    .or_else(|| config.client_id.clone())
    .unwrap_or_default();
  let mut refresh_params: Vec<(String, String)> = vec![
    ("grant_type".to_string(), "refresh_token".to_string()),
    ("refresh_token".to_string(), refresh_token.to_string()),
  ];
  push_nonempty_param(&mut refresh_params, "client_id", &client_id);
  push_present_param(&mut refresh_params, "resource", resource.as_deref());
  let token = exchange_token(http, &token_endpoint, &refresh_params).await?;
  Ok(to_credentials(
    token,
    &token_endpoint,
    &client_id,
    endpoint.as_deref(),
    resource.as_deref(),
    issuer.as_deref(),
    refresh.as_deref(),
  ))
}

#[cfg(test)]
#[path = "oauth_tests.rs"]
mod tests;
