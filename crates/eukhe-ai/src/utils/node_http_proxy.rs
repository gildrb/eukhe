use url::Url;

use eukhe_types::pi_ai::ProviderEnv;

use super::provider_env::get_provider_env_value;

/// Default ports of the schemes `proxy-from-env` knows.
fn default_proxy_port(protocol: &str) -> Option<u16> {
  const PORTS: [(&str, u16); 6] = [
    ("ftp", 21),
    ("gopher", 70),
    ("http", 80),
    ("ws", 80),
    ("https", 443),
    ("wss", 443),
  ];
  PORTS
    .iter()
    .find_map(|(scheme, port)| (*scheme == protocol).then_some(*port))
}

/// Error message for SOCKS/PAC proxy URLs.
pub const UNSUPPORTED_PROXY_PROTOCOL_MESSAGE: &str =
    "Unsupported proxy protocol. SOCKS and PAC proxy URLs are not supported; use an HTTP or HTTPS proxy URL.";

/// Proxy resolution failures.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ProxyError {
  /// `Invalid proxy URL "<proxy>": <reason>`.
  #[error("Invalid proxy URL {proxy}: {reason}", proxy = serde_json::Value::String(.proxy.clone()))]
  InvalidUrl { proxy: String, reason: String },
  /// A proxy URL whose protocol is not `http:` or `https:`.
  #[error("{UNSUPPORTED_PROXY_PROTOCOL_MESSAGE} Got {protocol}")]
  UnsupportedProtocol { protocol: String },
  /// `reqwest` rejected the proxy URL.
  #[error("{0}")]
  Client(String),
}

/// Process-environment lookup (injectable for tests).
type ProcessEnv<'a> = &'a dyn Fn(&str) -> Option<String>;

fn process_env(name: &str) -> Option<String> {
  get_provider_env_value(name, None)
}

// Keys come from literal lowercase names or the parsed URL's scheme.
fn get_proxy_env(key: &str, env: Option<&ProviderEnv>, process: ProcessEnv<'_>) -> Option<String> {
  let uppercase_key = key.to_ascii_uppercase();
  let scoped = |name: &str| {
    env
      .and_then(|env| env.get(name))
      .filter(|value| !value.is_empty())
      .cloned()
  };
  scoped(key)
    .or_else(|| scoped(&uppercase_key))
    .or_else(|| process(key))
    .or_else(|| process(&uppercase_key))
}

fn strip_brackets(host: &str) -> &str {
  if host.starts_with('[') && host.ends_with(']') {
    &host[1..host.len() - 1]
  } else {
    host
  }
}

/// Decimal port prefix. The entry splitter already consumed JS whitespace.
fn parse_int(text: &str) -> Option<i64> {
  let (negative, digits) = if let Some(rest) = text.strip_prefix('-') {
    (true, rest)
  } else if let Some(rest) = text.strip_prefix('+') {
    (false, rest)
  } else {
    (false, text)
  };
  let end = digits.bytes().take_while(u8::is_ascii_digit).count();
  let value: i64 = digits[..end].parse().ok()?;
  Some(if negative { -value } else { value })
}

/// Entries borrow the lowercased list. Unbracketed IPv6 has no port suffix.
fn parse_no_proxy_entry(entry: &str) -> (&str, i64) {
  if let Some((host, rest)) = entry
    .strip_prefix('[')
    .and_then(|inner| inner.split_once(']'))
  {
    return (
      host,
      rest.strip_prefix(':').and_then(parse_int).unwrap_or(0),
    );
  }
  entry
    .split_once(':')
    .filter(|(_, port)| !port.contains(':'))
    .and_then(|(host, port)| parse_int(port).map(|port| (host, port)))
    .unwrap_or((entry, 0))
}

fn should_proxy_hostname(
  hostname: &str,
  port: i64,
  env: Option<&ProviderEnv>,
  process: ProcessEnv<'_>,
) -> bool {
  let Some(no_proxy) = get_proxy_env("no_proxy", env, process) else {
    return true;
  };
  if no_proxy == "*" {
    return false;
  }
  let lowered = hostname.to_lowercase();
  let normalized_target_host = strip_brackets(&lowered);
  no_proxy
    .to_lowercase()
    .split(|c| c == ',' || super::js::is_js_whitespace(c))
    .all(|entry| {
      let (host, entry_port) = parse_no_proxy_entry(entry);
      if entry_port != 0 && entry_port != port {
        return true;
      }
      let domain = strip_brackets(host);
      let domain = domain.strip_prefix('*').unwrap_or(domain);
      let domain = domain.strip_prefix('.').unwrap_or(domain);
      domain.is_empty()
        || normalized_target_host
          .strip_suffix(domain)
          .is_none_or(|prefix| !prefix.is_empty() && !prefix.ends_with('.'))
    })
}

fn get_proxy_for_url(
  target_url: &str,
  env: Option<&ProviderEnv>,
  process: ProcessEnv<'_>,
) -> Option<String> {
  let parsed_url = Url::parse(target_url).ok()?;
  let host = parsed_url.host_str().filter(|host| !host.is_empty())?;
  let protocol = parsed_url.scheme();
  let hostname = strip_brackets(host);
  let port = parsed_url
    .port()
    .map(i64::from)
    .filter(|port| *port != 0)
    .or_else(|| default_proxy_port(protocol).map(i64::from))
    .unwrap_or(0);
  if !should_proxy_hostname(hostname, port, env, process) {
    return None;
  }
  let proxy = get_proxy_env(&format!("{protocol}_proxy"), env, process)
    .or_else(|| get_proxy_env("all_proxy", env, process))?;
  Some(if proxy.contains("://") {
    proxy
  } else {
    format!("{protocol}://{proxy}")
  })
}

fn resolve_with(
  target_url: &str,
  env: Option<&ProviderEnv>,
  process: ProcessEnv<'_>,
) -> Result<Option<Url>, ProxyError> {
  let Some(proxy) = get_proxy_for_url(target_url, env, process) else {
    return Ok(None);
  };
  let Ok(proxy_url) = Url::parse(&proxy) else {
    return Err(::core::convert::Into::into(ProxyError::InvalidUrl {
      proxy,
      reason: "Invalid URL".to_owned(),
    }));
  };
  if matches!(proxy_url.scheme(), "http" | "https") {
    Ok(Some(proxy_url))
  } else {
    Err(ProxyError::UnsupportedProtocol {
      protocol: format!("{}:", proxy_url.scheme()),
    })
  }
}

/// The HTTP(S) proxy for requests to `target_url`, from `env` overrides then
/// the process environment (`<scheme>_proxy`, `all_proxy`, `no_proxy`, either case).
///
/// # Errors
///
/// [`ProxyError::InvalidUrl`] for an unparsable proxy value and
/// [`ProxyError::UnsupportedProtocol`] for SOCKS/PAC/other schemes.
pub fn resolve_http_proxy_url_for_target(
  target_url: &str,
  env: Option<&ProviderEnv>,
) -> Result<Option<Url>, ProxyError> {
  resolve_with(target_url, env, &process_env)
}

/// The `reqwest` proxy config for requests to `target_url` (the Node HTTP
/// agent the TS module configures).
///
/// # Errors
///
/// See [`resolve_http_proxy_url_for_target`]; [`ProxyError::Client`] when
/// `reqwest` rejects the URL.
pub fn reqwest_proxy_for_target(
  target_url: &str,
  env: Option<&ProviderEnv>,
) -> Result<Option<reqwest::Proxy>, ProxyError> {
  resolve_http_proxy_url_for_target(target_url, env)?
    .map(|url| reqwest::Proxy::all(url).map_err(|error| ProxyError::Client(error.to_string())))
    .transpose()
}

#[cfg(test)]
#[path = "node_http_proxy_tests.rs"]
mod tests;
