//! HTTP(S) proxy resolution from `*_proxy` / `no_proxy` environment values
//! (the `proxy-from-env` rules), and the matching `reqwest` proxy config.

use url::Url;

use eukhe_types::pi_ai::ProviderEnv;

use super::provider_env::get_provider_env_value;

/// Default ports of the schemes `proxy-from-env` knows.
fn default_proxy_port(protocol: &str) -> Option<u16> {
    match protocol {
        "ftp" => Some(21),
        "gopher" => Some(70),
        "http" | "ws" => Some(80),
        "https" | "wss" => Some(443),
        _ => None,
    }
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
        env.and_then(|env| env.get(name))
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
    let (negative, digits) = match text.as_bytes().first() {
        Some(b'-') => (true, &text[1..]),
        Some(b'+') => (false, &text[1..]),
        _ => (false, text),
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
    let proxy_url = Url::parse(&proxy).map_err(|_| ProxyError::InvalidUrl {
        proxy,
        reason: "Invalid URL".to_owned(),
    })?;
    match proxy_url.scheme() {
        "http" | "https" => Ok(Some(proxy_url)),
        other => Err(ProxyError::UnsupportedProtocol {
            protocol: format!("{other}:"),
        }),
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
mod tests {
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
}
