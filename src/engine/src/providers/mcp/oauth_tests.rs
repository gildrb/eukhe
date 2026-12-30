use super::super::oauth_callback::{callback_range_stages, CALLBACK_PORT_LOCK};
use super::*;
use crate::providers::auth::redirect_input::RedirectInputError;
use crate::providers::mcp::oauth_http::{OAuthHttpRequest, OAuthHttpResponse};
use std::collections::{HashMap, VecDeque};
use std::sync::Mutex;

/// A scripted transport: url -> queued responses (the last one
/// repeats). Unknown urls fail the request (the TS suite throws on
/// unexpected fetches).
struct ScriptedHttp {
  responses: Mutex<HashMap<String, VecDeque<OAuthHttpResponse>>>,
  seen: Mutex<Vec<(String, Option<String>)>>,
}

impl ScriptedHttp {
  fn new(responses: Vec<(&str, u16, Option<&str>, &str)>) -> Self {
    let mut queued: HashMap<String, VecDeque<OAuthHttpResponse>> = HashMap::new();
    for (url, status, header, body) in responses {
      let mut headers = vec![("content-type".to_string(), "application/json".to_string())];
      if let Some(header) = header {
        headers.push(("www-authenticate".to_string(), header.to_string()));
      }
      queued
        .entry(url.to_string())
        .or_default()
        .push_back(OAuthHttpResponse {
          status,
          headers,
          body: body.to_string(),
        });
    }
    ScriptedHttp {
      responses: Mutex::new(queued),
      seen: Mutex::new(Vec::new()),
    }
  }

  fn bodies(&self, url: &str) -> Vec<String> {
    self
      .seen
      .lock()
      .unwrap()
      .iter()
      .filter(|(seen, _)| seen == url)
      .map(|(_, body)| body.clone().unwrap_or_default())
      .collect()
  }
}

impl OAuthHttp for ScriptedHttp {
  fn request(
    &self,
    request: OAuthHttpRequest,
  ) -> futures::future::BoxFuture<'_, Result<OAuthHttpResponse>> {
    Box::pin(async move {
      self
        .seen
        .lock()
        .unwrap()
        .push((request.url.clone(), request.body.clone()));
      let response = self
        .responses
        .lock()
        .unwrap()
        .get_mut(&request.url)
        .and_then(|queue| {
          if queue.len() > 1 {
            queue.pop_front()
          } else {
            queue.front().cloned()
          }
        });
      response.ok_or_else(|| anyhow!("unexpected request: {}", request.url))
    })
  }
}

fn json_response(body: &serde_json::Value) -> String {
  body.to_string()
}

/// A login UI with a manual-paste surface: the paste is derived from
/// the authorization URL the way a user would (their own redirect URL
/// plus the code), after an optional fixed first input; `pending`
/// holds every field open instead (the browser path wins). Rejections
/// and dropped fields are recorded.
struct TestUi {
  auth_url: Mutex<String>,
  manual: Mutex<Option<String>>,
  pending: bool,
  progress: Mutex<Vec<String>>,
  rejections: Mutex<Vec<String>>,
  dropped_fields: std::sync::Arc<std::sync::atomic::AtomicUsize>,
}

/// Counts a dropped pending field.
struct DropCounter(std::sync::Arc<std::sync::atomic::AtomicUsize>);

impl Drop for DropCounter {
  fn drop(&mut self) {
    self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
  }
}

impl TestUi {
  fn with_manual_input(input: &str) -> Self {
    TestUi {
      manual: Mutex::new(Some(input.to_string())),
      ..TestUi::from_auth_url()
    }
  }
  fn from_auth_url() -> Self {
    TestUi {
      auth_url: Mutex::new(String::new()),
      manual: Mutex::new(None),
      pending: false,
      progress: Mutex::new(Vec::new()),
      rejections: Mutex::new(Vec::new()),
      dropped_fields: std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0)),
    }
  }
  fn rejections(&self) -> Vec<String> {
    self.rejections.lock().unwrap().clone()
  }
  fn auth_param(&self, name: &str) -> Option<String> {
    Url::parse(&self.auth_url.lock().unwrap())
      .ok()?
      .query_pairs()
      .find(|(key, _)| key == name)
      .map(|(_, value)| value.to_string())
  }
}

impl McpLoginUi for std::sync::Arc<TestUi> {
  fn on_progress(&self, message: &str) {
    self.progress.lock().unwrap().push(message.to_string());
  }
  fn on_auth(&self, url: &str, _instructions: &str) {
    *self.auth_url.lock().unwrap() = url.to_string();
  }
  fn on_prompt(
    &self,
    _message: &str,
    _placeholder: &str,
  ) -> Pin<Box<dyn Future<Output = Result<String>> + Send>> {
    Box::pin(async { Err(anyhow!("prompt surface unavailable in tests")) })
  }
  fn on_manual_code_input(&self) -> Option<Pin<Box<dyn Future<Output = Option<String>> + Send>>> {
    if self.pending {
      let counter = DropCounter(std::sync::Arc::clone(&self.dropped_fields));
      return Some(Box::pin(async move {
        let _counter = counter;
        std::future::pending::<Option<String>>().await
      }));
    }
    // The paste surface exists once a login is live (the surface
    // resolves from the authorization URL like a user would).
    let ui = std::sync::Arc::clone(self);
    Some(Box::pin(async move {
      if let Some(input) = ui.manual.lock().unwrap().take() {
        return Some(input);
      }
      let redirect = ui.auth_param("redirect_uri")?;
      let state = ui.auth_param("state")?;
      Some(format!("{redirect}?code=the-code&state={state}"))
    }))
  }
  fn on_input_rejected(&self, reason: &str) {
    self.rejections.lock().unwrap().push(reason.to_string());
  }
}

fn test_ui() -> std::sync::Arc<TestUi> {
  std::sync::Arc::new(TestUi::from_auth_url())
}

const RESOURCE: &str = "https://mcp.plane.so/http/mcp";
const PLANE_ISSUER: &str = "https://mcp.plane.so/http";
const PLANE_PRM_URL: &str = "https://mcp.plane.so/.well-known/oauth-protected-resource/http/mcp";
const PLANE_META_URL: &str = "https://mcp.plane.so/.well-known/oauth-authorization-server/http";
const PLANE_REGISTER: &str = "https://mcp.plane.so/http/register";
const PLANE_TOKEN: &str = "https://mcp.plane.so/http/token";
const PLANE_AUTHORIZE: &str = "https://mcp.plane.so/http/authorize";
const ORIGIN_URL: &str = "https://srv.test/mcp";
const ORIGIN_META_URL: &str = "https://srv.test/.well-known/oauth-authorization-server";
const ORIGIN_AUTHORIZE: &str = "https://srv.test/authorize";
const ORIGIN_REGISTER: &str = "https://srv.test/register";
const ORIGIN_TOKEN: &str = "https://srv.test/token";

fn plane_meta() -> serde_json::Value {
  serde_json::json!({
      "issuer": PLANE_ISSUER,
      "authorization_endpoint": PLANE_AUTHORIZE,
      "token_endpoint": PLANE_TOKEN,
      "registration_endpoint": PLANE_REGISTER,
      "scopes_supported": ["read", "write"],
  })
}

fn origin_meta() -> serde_json::Value {
  serde_json::json!({
      "issuer": "https://srv.test/tenant",
      "authorization_endpoint": ORIGIN_AUTHORIZE,
      "token_endpoint": ORIGIN_TOKEN,
      "registration_endpoint": ORIGIN_REGISTER,
      "scopes_supported": ["read", "write"],
  })
}

fn config(server: &str, url: &str) -> McpOAuthConfig {
  McpOAuthConfig {
    server: server.to_string(),
    label: server.to_string(),
    url: url.to_string(),
    client_id: None,
    scopes: None,
  }
}

/// PRM metadata, its issuer's metadata, DCR, and the token endpoint —
/// the full Plane-style login through a manual paste.
#[tokio::test]
async fn discovers_protected_resource_metadata_and_external_issuer() {
  let _ports = CALLBACK_PORT_LOCK.lock().await;
  let http = ScriptedHttp::new(vec![
    (RESOURCE, 401, None, ""),
    (
      PLANE_PRM_URL,
      200,
      None,
      &json_response(&serde_json::json!({
          "resource": RESOURCE,
          "authorization_servers": [PLANE_ISSUER],
      })),
    ),
    (PLANE_META_URL, 200, None, &json_response(&plane_meta())),
    (
      PLANE_REGISTER,
      200,
      None,
      &json_response(&serde_json::json!({ "client_id": "plane-client" })),
    ),
    (
      PLANE_TOKEN,
      200,
      None,
      &json_response(&serde_json::json!({
          "access_token": "access-1",
          "refresh_token": "refresh-1",
          "expires_in": 3600,
      })),
    ),
  ]);
  let ui = test_ui();
  let credentials = mcp_login(&http, &config("plane", RESOURCE), &ui)
    .await
    .unwrap();
  match &credentials {
    AuthCredential::Oauth {
      access,
      refresh,
      endpoint,
      token_endpoint,
      client_id,
      resource,
      issuer,
      ..
    } => {
      assert_eq!(access, "access-1");
      assert_eq!(refresh.as_deref(), Some("refresh-1"));
      assert_eq!(endpoint.as_deref(), Some(RESOURCE));
      assert_eq!(token_endpoint.as_deref(), Some(PLANE_TOKEN));
      assert_eq!(client_id.as_deref(), Some("plane-client"));
      assert_eq!(resource.as_deref(), Some(RESOURCE));
      assert_eq!(issuer.as_deref(), Some(PLANE_ISSUER));
    }
    other => panic!("oauth credential expected, got {other:?}"),
  }
  // The authorization URL carries the client, the resource, and the
  // server's advertised scopes.
  let auth_url = Url::parse(&ui.auth_url.lock().unwrap()).unwrap();
  let param = |name: &str| {
    auth_url
      .query_pairs()
      .find(|(key, _)| key == name)
      .map(|(_, value)| value.to_string())
  };
  assert_eq!(param("client_id").as_deref(), Some("plane-client"));
  assert_eq!(param("resource").as_deref(), Some(RESOURCE));
  assert_eq!(param("scope").as_deref(), Some("read write"));
  assert_eq!(param("code_challenge_method").as_deref(), Some("S256"));
  // The token request carried the resource indicator.
  let token_request = http
    .seen
    .lock()
    .unwrap()
    .iter()
    .find(|(url, _)| url == PLANE_TOKEN)
    .cloned()
    .unwrap();
  let body = token_request.1.unwrap();
  assert!(body.contains("grant_type=authorization_code"));
  let encoded_resource = url::form_urlencoded::Serializer::new(String::new())
    .append_pair("resource", RESOURCE)
    .finish();
  assert!(body.contains(&encoded_resource));
}

/// Origin-level discovery when the server serves no RFC 9728 metadata.
#[tokio::test]
async fn origin_level_metadata_without_protected_resource() {
  let _ports = CALLBACK_PORT_LOCK.lock().await;
  let origin_prm = "https://srv.test/.well-known/oauth-protected-resource/mcp";
  let http = ScriptedHttp::new(vec![
    (ORIGIN_URL, 404, None, ""),
    (origin_prm, 404, None, ""),
    (ORIGIN_META_URL, 200, None, &json_response(&origin_meta())),
    (
      ORIGIN_REGISTER,
      200,
      None,
      &json_response(&serde_json::json!({ "client_id": "origin-client" })),
    ),
    (
      ORIGIN_TOKEN,
      200,
      None,
      &json_response(&serde_json::json!({
          "access_token": "origin-access",
          "refresh_token": "origin-refresh",
          "expires_in": 3600,
      })),
    ),
  ]);
  let ui = test_ui();
  let credentials = mcp_login(&http, &config("origin", ORIGIN_URL), &ui)
    .await
    .unwrap();
  match &credentials {
    AuthCredential::Oauth {
      access,
      endpoint,
      resource,
      issuer,
      ..
    } => {
      assert_eq!(access, "origin-access");
      assert_eq!(endpoint.as_deref(), Some(ORIGIN_URL));
      assert_eq!(*resource, None);
      assert_eq!(*issuer, None);
    }
    other => panic!("oauth credential expected, got {other:?}"),
  }
  // No resource parameter on the authorization URL.
  let auth_url = Url::parse(&ui.auth_url.lock().unwrap()).unwrap();
  assert!(!auth_url.query_pairs().any(|(key, _)| key == "resource"));
  // The root PRM location is never probed for a pathful resource.
  assert!(!http
    .seen
    .lock()
    .unwrap()
    .iter()
    .any(|(url, _)| url == "https://srv.test/.well-known/oauth-protected-resource"));
}

/// A `WWW-Authenticate` resource pointer wins over the derived location.
#[tokio::test]
async fn www_authenticate_pointer_preferred() {
  let _ports = CALLBACK_PORT_LOCK.lock().await;
  let pointer = "https://metadata.example/resources/plane";
  let http = ScriptedHttp::new(vec![
    (
      RESOURCE,
      401,
      Some(r#"Bearer realm="mcp", resource_metadata="https://metadata.example/resources/plane""#),
      "",
    ),
    (
      pointer,
      200,
      None,
      &json_response(&serde_json::json!({
          "resource": RESOURCE,
          "authorization_servers": [PLANE_ISSUER],
      })),
    ),
    (PLANE_META_URL, 200, None, &json_response(&plane_meta())),
    (
      PLANE_REGISTER,
      200,
      None,
      &json_response(&serde_json::json!({ "client_id": "pointer-client" })),
    ),
    (
      PLANE_TOKEN,
      200,
      None,
      &json_response(&serde_json::json!({ "access_token": "pointer-access" })),
    ),
  ]);
  let ui = test_ui();
  let credentials = mcp_login(&http, &config("plane", RESOURCE), &ui)
    .await
    .unwrap();
  match &credentials {
    AuthCredential::Oauth {
      access,
      resource,
      issuer,
      ..
    } => {
      assert_eq!(access, "pointer-access");
      assert_eq!(resource.as_deref(), Some(RESOURCE));
      assert_eq!(issuer.as_deref(), Some(PLANE_ISSUER));
    }
    other => panic!("oauth credential expected, got {other:?}"),
  }
  // The derived PRM URL was never fetched.
  assert!(!http
    .seen
    .lock()
    .unwrap()
    .iter()
    .any(|(url, _)| url == PLANE_PRM_URL));
}

/// Metadata for a different resource fails closed.
#[tokio::test]
async fn protected_resource_mismatch_fails() {
  let http = ScriptedHttp::new(vec![
    (RESOURCE, 401, None, ""),
    (
      PLANE_PRM_URL,
      200,
      None,
      &json_response(&serde_json::json!({
          "resource": "https://attacker.example/mcp",
          "authorization_servers": [PLANE_ISSUER],
      })),
    ),
  ]);
  let error = mcp_login(&http, &config("plane", RESOURCE), &test_ui())
    .await
    .unwrap_err()
    .to_string();
  assert!(error.contains("resource does not exactly match"), "{error}");
}

/// An issuer that does not exactly match the PRM-selected one fails.
#[tokio::test]
async fn prm_selected_issuer_must_match_exactly() {
  let http = ScriptedHttp::new(vec![
    (RESOURCE, 401, None, ""),
    (
      PLANE_PRM_URL,
      200,
      None,
      &json_response(&serde_json::json!({
          "resource": RESOURCE,
          "authorization_servers": [PLANE_ISSUER],
      })),
    ),
    (
      PLANE_META_URL,
      200,
      None,
      &json_response(&serde_json::json!({
          "issuer": "https://wrong.example",
          "authorization_endpoint": PLANE_AUTHORIZE,
          "token_endpoint": PLANE_TOKEN,
      })),
    ),
    (
      "https://mcp.plane.so/http/.well-known/openid-configuration",
      404,
      None,
      "",
    ),
  ]);
  let error = mcp_login(&http, &config("plane", RESOURCE), &test_ui())
    .await
    .unwrap_err()
    .to_string();
  assert!(error.contains("issuer does not exactly match"), "{error}");
}

/// Pathful OIDC metadata when RFC 8414 serves a non-metadata document.
#[tokio::test]
async fn pathful_oidc_fallback() {
  let _ports = CALLBACK_PORT_LOCK.lock().await;
  let issuer = "https://login.example/tenant";
  let oidc_meta = "https://login.example/tenant/.well-known/openid-configuration";
  let oidc = serde_json::json!({
      "issuer": issuer,
      "authorization_endpoint": "https://login.example/tenant/authorize",
      "token_endpoint": "https://login.example/tenant/token",
      "registration_endpoint": "https://login.example/tenant/register",
      "scopes_supported": ["read", "write"],
  });
  let http = ScriptedHttp::new(vec![
    (RESOURCE, 404, None, ""),
    (
      PLANE_PRM_URL,
      200,
      None,
      &json_response(&serde_json::json!({
          "resource": RESOURCE,
          "authorization_servers": [issuer],
      })),
    ),
    (
      "https://login.example/.well-known/oauth-authorization-server/tenant",
      200,
      None,
      "<html>not metadata</html>",
    ),
    (oidc_meta, 200, None, &json_response(&oidc)),
    (
      "https://login.example/tenant/register",
      200,
      None,
      &json_response(&serde_json::json!({ "client_id": "c" })),
    ),
    (
      "https://login.example/tenant/token",
      200,
      None,
      &json_response(&serde_json::json!({ "access_token": "a", "expires_in": 60 })),
    ),
  ]);
  let credentials = mcp_login(&http, &config("plane", RESOURCE), &test_ui())
    .await
    .unwrap();
  match &credentials {
    AuthCredential::Oauth {
      resource, issuer, ..
    } => {
      assert_eq!(resource.as_deref(), Some(RESOURCE));
      assert_eq!(issuer.as_deref(), Some("https://login.example/tenant"));
    }
    other => panic!("oauth credential expected, got {other:?}"),
  }
}

/// Servers without a registration endpoint need a pre-registered id.
#[tokio::test]
async fn dynamic_registration_unavailable_fails_clearly() {
  let meta = serde_json::json!({
      "issuer": "https://srv.test/tenant",
      "authorization_endpoint": ORIGIN_AUTHORIZE,
      "token_endpoint": ORIGIN_TOKEN,
  });
  let origin_prm = "https://srv.test/.well-known/oauth-protected-resource/mcp";
  let http = ScriptedHttp::new(vec![
    (ORIGIN_URL, 404, None, ""),
    (origin_prm, 404, None, ""),
    (ORIGIN_META_URL, 200, None, &json_response(&meta)),
  ]);
  let error = mcp_login(&http, &config("slackish", ORIGIN_URL), &test_ui())
    .await
    .unwrap_err()
    .to_string();
  assert!(error.contains("dynamic client registration"), "{error}");
}

/// A redirected token POST fails instead of following the redirect.
#[tokio::test]
async fn redirected_token_post_rejected() {
  let credentials = AuthCredential::Oauth {
    access: "a".to_string(),
    refresh: Some("r".to_string()),
    expires: 0,
    account_id: None,
    endpoint: Some(ORIGIN_URL.to_string()),
    token_endpoint: Some(ORIGIN_TOKEN.to_string()),
    client_id: Some("c".to_string()),
    resource: None,
    issuer: None,
    enterprise_url: None,
  };
  let origin_prm = "https://srv.test/.well-known/oauth-protected-resource/mcp";
  let http = ScriptedHttp::new(vec![
    (ORIGIN_URL, 404, None, ""),
    (origin_prm, 404, None, ""),
    (ORIGIN_META_URL, 200, None, &json_response(&origin_meta())),
    (ORIGIN_TOKEN, 302, None, "redirect"),
  ]);
  let error = mcp_refresh_token(&http, &config("origin", ORIGIN_URL), &credentials)
    .await
    .unwrap_err()
    .to_string();
  assert!(error.contains("Token request to"), "{error}");
}

/// Refresh keeps the stored bindings and the resource indicator, and
/// keeps the prior refresh token when the server omits a new one.
#[tokio::test]
async fn refresh_validates_bindings() {
  let credentials = AuthCredential::Oauth {
    access: "access-1".to_string(),
    refresh: Some("old-refresh".to_string()),
    expires: 0,
    account_id: None,
    endpoint: Some(RESOURCE.to_string()),
    token_endpoint: Some(PLANE_TOKEN.to_string()),
    client_id: Some("client-xyz".to_string()),
    resource: Some(RESOURCE.to_string()),
    issuer: Some(PLANE_ISSUER.to_string()),
    enterprise_url: None,
  };
  let http = ScriptedHttp::new(vec![
    (RESOURCE, 401, None, ""),
    (
      PLANE_PRM_URL,
      200,
      None,
      &json_response(&serde_json::json!({
          "resource": RESOURCE,
          "authorization_servers": [PLANE_ISSUER],
      })),
    ),
    (PLANE_META_URL, 200, None, &json_response(&plane_meta())),
    (
      PLANE_TOKEN,
      200,
      None,
      &json_response(&serde_json::json!({
          "access_token": "access-2",
          "expires_in": 1800,
      })),
    ),
  ]);
  let refreshed = mcp_refresh_token(&http, &config("plane", RESOURCE), &credentials)
    .await
    .unwrap();
  match &refreshed {
    AuthCredential::Oauth {
      access,
      refresh,
      endpoint,
      resource,
      issuer,
      token_endpoint,
      ..
    } => {
      assert_eq!(access, "access-2");
      // Some servers omit refresh_token on refresh; the prior one
      // stays.
      assert_eq!(refresh.as_deref(), Some("old-refresh"));
      assert_eq!(endpoint.as_deref(), Some(RESOURCE));
      assert_eq!(resource.as_deref(), Some(RESOURCE));
      assert_eq!(issuer.as_deref(), Some(PLANE_ISSUER));
      assert_eq!(token_endpoint.as_deref(), Some(PLANE_TOKEN));
    }
    other => panic!("oauth credential expected, got {other:?}"),
  }
  // The refresh request carried the resource and the stored client.
  let token_request = http
    .seen
    .lock()
    .unwrap()
    .iter()
    .find(|(url, _)| url == PLANE_TOKEN)
    .cloned()
    .unwrap();
  let body = token_request.1.unwrap();
  assert!(body.contains("grant_type=refresh_token"));
  assert!(body.contains("refresh_token=old-refresh"));
  assert!(body.contains("client_id=client-xyz"));

  // A different endpoint requires a fresh login.
  let retargeted = AuthCredential::Oauth {
    access: "a".to_string(),
    refresh: Some("r".to_string()),
    expires: 0,
    account_id: None,
    endpoint: Some("https://other.test/mcp".to_string()),
    token_endpoint: None,
    client_id: None,
    resource: None,
    issuer: None,
    enterprise_url: None,
  };
  let error = mcp_refresh_token(&http, &config("plane", RESOURCE), &retargeted)
    .await
    .unwrap_err()
    .to_string();
  assert!(error.contains("not bound"), "{error}");

  // A stored token endpoint that drifted from current metadata is
  // refused without ever being contacted.
  let drifted = AuthCredential::Oauth {
    access: "a".to_string(),
    refresh: Some("r".to_string()),
    expires: 0,
    account_id: None,
    endpoint: Some(RESOURCE.to_string()),
    token_endpoint: Some("https://attacker.example/token".to_string()),
    client_id: Some("client-xyz".to_string()),
    resource: Some(RESOURCE.to_string()),
    issuer: Some(PLANE_ISSUER.to_string()),
    enterprise_url: None,
  };
  let error = mcp_refresh_token(&http, &config("plane", RESOURCE), &drifted)
    .await
    .unwrap_err()
    .to_string();
  assert!(error.contains("token endpoint does not match"), "{error}");
  assert!(!http
    .seen
    .lock()
    .unwrap()
    .iter()
    .any(|(url, _)| url == "https://attacker.example/token"));
}

/// A discovery-mode change (origin-only credentials against a
/// resource-bound server) requires a fresh login.
#[tokio::test]
async fn discovery_mode_change_requires_relogin() {
  let credentials = AuthCredential::Oauth {
    access: "origin-access".to_string(),
    refresh: Some("origin-refresh".to_string()),
    expires: 0,
    account_id: None,
    endpoint: Some(RESOURCE.to_string()),
    token_endpoint: Some(PLANE_TOKEN.to_string()),
    client_id: Some("origin-client".to_string()),
    resource: None,
    issuer: None,
    enterprise_url: None,
  };
  let http = ScriptedHttp::new(vec![
    (RESOURCE, 401, None, ""),
    (
      PLANE_PRM_URL,
      200,
      None,
      &json_response(&serde_json::json!({
          "resource": RESOURCE,
          "authorization_servers": [PLANE_ISSUER],
      })),
    ),
    (PLANE_META_URL, 200, None, &json_response(&plane_meta())),
  ]);
  let error = mcp_refresh_token(&http, &config("plane", RESOURCE), &credentials)
    .await
    .unwrap_err()
    .to_string();
  assert!(error.contains("discovery mode changed"), "{error}");
  assert!(!http
    .seen
    .lock()
    .unwrap()
    .iter()
    .any(|(url, _)| url == PLANE_TOKEN));
}

/// The origin-level fixture: discovery, registration, and the token
/// endpoint's queued answers.
fn origin_http(token_answers: Vec<(u16, &str)>) -> ScriptedHttp {
  let mut responses = vec![
    (ORIGIN_URL, 404, None, ""),
    (
      "https://srv.test/.well-known/oauth-protected-resource/mcp",
      404,
      None,
      "",
    ),
  ];
  let meta = json_response(&origin_meta());
  let client = json_response(&serde_json::json!({ "client_id": "c" }));
  responses.push((ORIGIN_META_URL, 200, None, meta.as_str()));
  responses.push((ORIGIN_REGISTER, 200, None, client.as_str()));
  for (status, body) in token_answers {
    responses.push((ORIGIN_TOKEN, status, None, body));
  }
  ScriptedHttp::new(responses)
}

fn token_param(body: &str, name: &str) -> Option<String> {
  url::form_urlencoded::parse(body.as_bytes())
    .find(|(key, _)| key == name)
    .map(|(_, value)| value.to_string())
}

/// The wrong-tab regression: a paste carrying another login's state
/// is a notice and a fresh field, never a failed login; the right
/// paste then exchanges exactly once with this login's redirect and
/// verifier.
#[tokio::test]
async fn a_wrong_state_paste_re_prompts_then_the_right_one_logs_in() {
  let _ports = CALLBACK_PORT_LOCK.lock().await;
  let http = origin_http(vec![(200, r#"{"access_token":"origin-access"}"#)]);
  let ui = std::sync::Arc::new(TestUi::with_manual_input(
    "http://localhost:53700/callback?code=stolen&state=other",
  ));
  let credentials = mcp_login(&http, &config("origin", ORIGIN_URL), &ui)
    .await
    .unwrap();
  assert!(matches!(
      &credentials,
      AuthCredential::Oauth { access, .. } if access == "origin-access"
  ));
  assert_eq!(
    ui.rejections(),
    vec![RedirectInputError::StateMismatch.to_string()]
  );
  let bodies = http.bodies(ORIGIN_TOKEN);
  assert_eq!(bodies.len(), 1);
  assert_eq!(token_param(&bodies[0], "code").as_deref(), Some("the-code"));
  assert_eq!(
    token_param(&bodies[0], "redirect_uri"),
    ui.auth_param("redirect_uri")
  );
  assert!(token_param(&bodies[0], "code_verifier").is_some());
}

/// A failed exchange keeps the login open: the endpoint's status and
/// body land as the notice, and the retried paste logs in with the
/// same verifier.
#[tokio::test]
async fn a_failed_exchange_re_prompts_and_the_retry_logs_in() {
  let _ports = CALLBACK_PORT_LOCK.lock().await;
  let http = origin_http(vec![
    (400, r#"{"error":"invalid_grant"}"#),
    (200, r#"{"access_token":"origin-access"}"#),
  ]);
  let ui = test_ui();
  mcp_login(&http, &config("origin", ORIGIN_URL), &ui)
    .await
    .unwrap();
  assert_eq!(
    ui.rejections(),
    vec![exchange_retry_notice(&format!(
      r#"Token request to {ORIGIN_TOKEN} failed: 400: {{"error":"invalid_grant"}}"#
    ))]
  );
  let bodies = http.bodies(ORIGIN_TOKEN);
  assert_eq!(bodies.len(), 2);
  assert_eq!(bodies[0], bodies[1], "the retry posts the same grant");
}

/// The browser callback wins over a pending paste: the paste field is
/// dropped and the redirect's code is exchanged.
#[tokio::test]
async fn the_browser_callback_wins_and_drops_the_paste() {
  let _ports = CALLBACK_PORT_LOCK.lock().await;
  if !callback_range_stages() {
    return; // the range is busy: this run cannot stage it.
  }
  let http = std::sync::Arc::new(origin_http(vec![(
    200,
    r#"{"access_token":"origin-access"}"#,
  )]));
  let ui = std::sync::Arc::new(TestUi {
    pending: true,
    ..TestUi::from_auth_url()
  });
  let flow = {
    let (http, ui) = (std::sync::Arc::clone(&http), std::sync::Arc::clone(&ui));
    tokio::spawn(async move { mcp_login(http.as_ref(), &config("origin", ORIGIN_URL), &ui).await })
  };
  let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
  let (redirect, state) = loop {
    if let (Some(redirect), Some(state)) = (ui.auth_param("redirect_uri"), ui.auth_param("state")) {
      break (redirect, state);
    }
    assert!(
      std::time::Instant::now() < deadline,
      "the flow never presented its url"
    );
    tokio::time::sleep(std::time::Duration::from_millis(10)).await;
  };
  let port = Url::parse(&redirect).unwrap().port().unwrap();
  let status = reqwest::Client::new()
    .get(format!(
      "http://127.0.0.1:{port}/callback?code=live-code&state={state}"
    ))
    .send()
    .await
    .unwrap()
    .status();
  assert_eq!(status.as_u16(), 200);
  tokio::time::timeout(std::time::Duration::from_secs(10), flow)
    .await
    .expect("the flow settles once the redirect lands")
    .unwrap()
    .unwrap();
  let bodies = http.bodies(ORIGIN_TOKEN);
  assert_eq!(bodies.len(), 1);
  assert_eq!(
    token_param(&bodies[0], "code").as_deref(),
    Some("live-code")
  );
  assert_eq!(
    ui.dropped_fields.load(std::sync::atomic::Ordering::SeqCst),
    1
  );
}

/// A pre-registered client id skips dynamic registration.
#[tokio::test]
async fn pre_registered_client_skips_registration() {
  let _ports = CALLBACK_PORT_LOCK.lock().await;
  let http = ScriptedHttp::new(vec![
    (ORIGIN_URL, 404, None, ""),
    (
      "https://srv.test/.well-known/oauth-protected-resource/mcp",
      404,
      None,
      "",
    ),
    (ORIGIN_META_URL, 200, None, &json_response(&origin_meta())),
    (
      ORIGIN_TOKEN,
      200,
      None,
      &json_response(&serde_json::json!({ "access_token": "root-access" })),
    ),
  ]);
  let ui = test_ui();
  let mut login_config = config("root", ORIGIN_URL);
  login_config.client_id = Some("root-client".to_string());
  let credentials = mcp_login(&http, &login_config, &ui).await.unwrap();
  match &credentials {
    AuthCredential::Oauth {
      access, client_id, ..
    } => {
      assert_eq!(access, "root-access");
      assert_eq!(client_id.as_deref(), Some("root-client"));
    }
    other => panic!("oauth credential expected, got {other:?}"),
  }
  assert!(!http
    .seen
    .lock()
    .unwrap()
    .iter()
    .any(|(url, _)| url == ORIGIN_REGISTER));
}

/// Every candidate busy: the login says why the browser cannot hand
/// it back, and the paste of the first candidate's redirect logs in.
#[tokio::test]
async fn busy_ports_name_the_range_and_the_paste_logs_in() {
  let _ports = CALLBACK_PORT_LOCK.lock().await;
  // Whatever this run cannot bind is held elsewhere: busy either way.
  let _blockers: Vec<std::net::TcpListener> = (0..CALLBACK_PORT_COUNT)
    .filter_map(|offset| {
      std::net::TcpListener::bind(("127.0.0.1", CALLBACK_PORT_BASE + offset)).ok()
    })
    .collect();
  let http = origin_http(vec![(200, r#"{"access_token":"origin-access"}"#)]);
  let ui = test_ui();
  let credentials = mcp_login(&http, &config("origin", ORIGIN_URL), &ui)
    .await
    .unwrap();
  assert!(matches!(
      &credentials,
      AuthCredential::Oauth { access, .. } if access == "origin-access"
  ));
  let progress = ui.progress.lock().unwrap().clone();
  assert!(
    progress
      .iter()
      .any(|line| line.starts_with("Ports 53700-53709 are busy")),
    "{progress:?}"
  );
  assert_eq!(
    ui.auth_param("redirect_uri"),
    Some(redirect_uri_for(CALLBACK_PORT_BASE))
  );
  let bodies = http.bodies(ORIGIN_TOKEN);
  assert_eq!(bodies.len(), 1);
  assert_eq!(token_param(&bodies[0], "code").as_deref(), Some("the-code"));
  assert_eq!(
    token_param(&bodies[0], "redirect_uri"),
    Some(redirect_uri_for(CALLBACK_PORT_BASE))
  );
  assert!(ui.rejections().is_empty(), "{:?}", ui.rejections());
}
