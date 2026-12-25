use std::collections::HashMap;

use super::*;

fn resolve(
  target: &str,
  process: &[(&str, &str)],
  env: Option<&ProviderEnv>,
) -> Result<Option<String>, ProxyError> {
  let process: HashMap<String, String> = process
    .iter()
    .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
    .collect();
  let lookup = move |name: &str| process.get(name).filter(|value| !value.is_empty()).cloned();
  resolve_with(target, env, &lookup).map(|url| url.map(|url| url.to_string()))
}

#[test]
fn respects_no_proxy_exclusions() {
  let process = [
    ("HTTPS_PROXY", "http://proxy.example:8080"),
    ("NO_PROXY", "bedrock-runtime.us-east-1.amazonaws.com"),
  ];
  assert_eq!(
    resolve(
      "https://bedrock-runtime.us-east-1.amazonaws.com",
      &process,
      None
    ),
    Ok(None)
  );
}

#[test]
fn resolves_http_and_https_proxy_urls() {
  let process = [("HTTPS_PROXY", "http://proxy.example:8080")];
  assert_eq!(
    resolve(
      "https://bedrock-runtime.us-east-1.amazonaws.com",
      &process,
      None
    ),
    Ok(Some("http://proxy.example:8080/".to_owned()))
  );
}

#[test]
fn prefers_scoped_proxy_env_aliases_before_process_env_aliases() {
  let process = [("https_proxy", "http://process-proxy.example:8080")];
  let env: ProviderEnv = [(
    "HTTPS_PROXY".to_owned(),
    "http://scoped-proxy.example:8080".to_owned(),
  )]
  .into_iter()
  .collect();
  assert_eq!(
    resolve(
      "https://bedrock-runtime.us-east-1.amazonaws.com",
      &process,
      Some(&env)
    ),
    Ok(Some("http://scoped-proxy.example:8080/".to_owned()))
  );
}

#[test]
fn rejects_socks_and_pac_proxy_urls_explicitly() {
  let process = [("HTTPS_PROXY", "socks5://proxy.example:1080")];
  let error = resolve(
    "https://bedrock-runtime.us-east-1.amazonaws.com",
    &process,
    None,
  )
  .unwrap_err();
  assert!(error
    .to_string()
    .contains(UNSUPPORTED_PROXY_PROTOCOL_MESSAGE));
  assert_eq!(
    error.to_string(),
    format!("{UNSUPPORTED_PROXY_PROTOCOL_MESSAGE} Got socks5:")
  );
}

#[test]
fn handles_subdomain_wildcards_ipv6_and_ports_in_no_proxy() {
  let process = [
    ("HTTPS_PROXY", "http://proxy.example:8080"),
    (
      "NO_PROXY",
      "example.com, .wildcard.org, *.star.net, ::1, [2001:db8::1], 127.0.0.1:8080",
    ),
  ];
  let proxied = Ok(Some("http://proxy.example:8080/".to_owned()));
  for target in [
    "https://example.com",
    "https://api.example.com",
    "https://wildcard.org",
    "https://api.wildcard.org",
    "https://star.net",
    "https://api.star.net",
    "https://[::1]:80",
    "https://[2001:db8::1]",
    "https://127.0.0.1:8080",
  ] {
    assert_eq!(resolve(target, &process, None), Ok(None), "{target}");
  }
  assert_eq!(resolve("https://notexample.com", &process, None), proxied);
  assert_eq!(resolve("https://127.0.0.1:3000", &process, None), proxied);
}

#[test]
fn reports_invalid_proxy_urls_like_the_ts_message() {
  let process = [("HTTPS_PROXY", "http://")];
  assert_eq!(
    resolve("https://example.com", &process, None)
      .unwrap_err()
      .to_string(),
    "Invalid proxy URL \"http://\": Invalid URL"
  );
}
