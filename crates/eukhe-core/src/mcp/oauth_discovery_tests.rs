use super::*;

#[test]
fn https_url_validation() {
  assert!(validated_https_url("https://mcp.example/mcp", ENDPOINT_LABEL).is_ok());
  let error = validated_https_url("notaurl", ENDPOINT_LABEL)
    .unwrap_err()
    .to_string();
  assert_eq!(error, "MCP endpoint must be an absolute HTTPS URL");
  let error = validated_https_url("http://insecure.example", ENDPOINT_LABEL)
    .unwrap_err()
    .to_string();
  assert_eq!(
    error,
    "MCP endpoint must be an absolute HTTPS URL without credentials or a fragment"
  );
  let error = validated_https_url("https://user:pw@example.com", ENDPOINT_LABEL)
    .unwrap_err()
    .to_string();
  assert_eq!(
    error,
    "MCP endpoint must be an absolute HTTPS URL without credentials or a fragment"
  );
}

#[test]
fn canonical_resource_forms() {
  assert_eq!(
    canonical_resource(&Url::parse("https://root.example/").unwrap()),
    "https://root.example"
  );
  assert_eq!(
    canonical_resource(&Url::parse("https://root.example").unwrap()),
    "https://root.example"
  );
  assert_eq!(
    canonical_resource(&Url::parse("https://root.example/mcp").unwrap()),
    "https://root.example/mcp"
  );
  let resource = Url::parse("https://mcp.example/mcp?tenant=a").unwrap();
  assert_eq!(
    canonical_resource(&resource),
    "https://mcp.example/mcp?tenant=a"
  );
  assert_eq!(
    resource_metadata_url(&resource),
    "https://mcp.example/.well-known/oauth-protected-resource/mcp?tenant=a"
  );
}

#[test]
fn authorization_server_metadata_urls_cover_both_locations() {
  let issuer = Url::parse("https://login.example/tenant").unwrap();
  assert_eq!(
    authorization_server_metadata_urls(&issuer),
    vec![
      "https://login.example/.well-known/oauth-authorization-server/tenant".to_string(),
      "https://login.example/tenant/.well-known/openid-configuration".to_string(),
    ]
  );
}

#[test]
fn metadata_validation_messages() {
  let issuer = "https://login.example/tenant";
  let error = authorization_server_metadata(&serde_json::json!({}), issuer, true)
    .unwrap_err()
    .to_string();
  assert_eq!(
    error,
    format!("Authorization server metadata for {issuer} is missing its issuer")
  );
  let error = authorization_server_metadata(
    &serde_json::json!({ "issuer": "https://wrong.example" }),
    issuer,
    true,
  )
  .unwrap_err()
  .to_string();
  assert_eq!(
    error,
    format!("Authorization server metadata issuer does not exactly match {issuer}")
  );
  let error = authorization_server_metadata(
    &serde_json::json!({ "issuer": "https://other.example/tenant" }),
    issuer,
    false,
  )
  .unwrap_err()
  .to_string();
  assert_eq!(
    error,
    "Origin authorization server metadata issuer must stay on https://login.example"
  );
  let error = authorization_server_metadata(&serde_json::json!({ "issuer": issuer }), issuer, true)
    .unwrap_err()
    .to_string();
  assert_eq!(
    error,
    format!("Authorization server metadata for {issuer} is missing required endpoints")
  );
  let metadata = authorization_server_metadata(
    &serde_json::json!({
        "issuer": issuer,
        "authorization_endpoint": "https://login.example/tenant/authorize",
        "token_endpoint": "https://login.example/tenant/token",
        "registration_endpoint": "https://login.example/tenant/register",
        "scopes_supported": ["read", "write"],
    }),
    issuer,
    true,
  )
  .unwrap();
  assert_eq!(
    metadata,
    AuthServerMetadata {
      issuer: issuer.to_string(),
      authorization_endpoint: "https://login.example/tenant/authorize".to_string(),
      token_endpoint: "https://login.example/tenant/token".to_string(),
      registration_endpoint: Some("https://login.example/tenant/register".to_string()),
      scopes_supported: Some(vec!["read".to_string(), "write".to_string()]),
    }
  );
}

#[test]
fn protected_resource_metadata_validation() {
  let error = resource_metadata(
    &serde_json::json!({ "resource": "https://other/mcp" }),
    "https://mcp.example/mcp",
  )
  .unwrap_err()
  .to_string();
  assert_eq!(
    error,
    "Protected-resource metadata resource does not exactly match https://mcp.example/mcp"
  );
  let error = resource_metadata(
    &serde_json::json!({ "resource": "https://mcp.example/mcp" }),
    "https://mcp.example/mcp",
  )
  .unwrap_err()
  .to_string();
  assert_eq!(
    error,
    "Protected-resource metadata has no authorization_servers"
  );
}

#[test]
fn www_authenticate_resource_metadata_pointer() {
  assert_eq!(
    header_resource_metadata(Some(
      r#"Bearer realm="mcp", resource_metadata="https://metadata.example/rm""#
    )),
    Some("https://metadata.example/rm".to_string())
  );
  assert_eq!(header_resource_metadata(None), None);
  assert_eq!(header_resource_metadata(Some("Basic realm=\"x\"")), None);
}

#[test]
fn pkce_shapes() {
  let (verifier, challenge) = generate_pkce();
  assert_eq!(verifier.len(), 43);
  assert_eq!(challenge.len(), 43);
  assert_ne!(verifier, challenge);
  let state = random_state();
  assert_eq!(state.len(), 43);
  assert_ne!(state, random_state());
}
