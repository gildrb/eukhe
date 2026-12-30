use std::collections::HashSet;
use std::path::Path;

use serde_json::Value;

use eukhe_core::providers::mcp::AcpMcpServerConfig;

#[derive(Debug, thiserror::Error)]
pub enum AcpMcpConfigError {
  #[error("MCP server names must start with an alphanumeric character and contain at most 64 alphanumeric, underscore, or hyphen characters")]
  InvalidServerName,
  #[error("duplicate MCP server name: {name}")]
  DuplicateServerName { name: String },
  #[error("MCP server {name} uses unsupported {kind} transport")]
  UnsupportedTransport { name: String, kind: &'static str },
  #[error("MCP server {name} has no stdio command")]
  MissingCommand { name: String },
  #[error("MCP server {name} has an invalid stdio command")]
  InvalidCommand { name: String },
  #[error("MCP server {server} has an empty {label} name")]
  EmptyEntryName { server: String, label: EntryLabel },
  #[error("MCP server {server} has duplicate {label} {name}")]
  DuplicateEntry {
    server: String,
    label: EntryLabel,
    name: String,
  },
  #[error("MCP server {server} has an invalid HTTP header")]
  InvalidHeader { server: String },
  #[error("MCP server {server} has an invalid environment entry")]
  InvalidEnvironmentEntry { server: String },
  #[error("MCP server {server} has an invalid HTTP URL")]
  InvalidUrl { server: String },
  #[error("MCP server {server} must use an HTTP(S) URL without embedded credentials")]
  UrlNotHttp { server: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntryLabel {
  Header,
  Environment,
}

impl std::fmt::Display for EntryLabel {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    f.write_str(match self {
      EntryLabel::Header => "header",
      EntryLabel::Environment => "environment",
    })
  }
}

#[derive(Debug, thiserror::Error)]
pub enum AcpMcpToolNameError {
  #[error("Invalid ACP MCP server name: {name}")]
  InvalidName { name: String },
}

#[derive(Debug)]
struct WireServer {
  name: String,
  kind: WireKind,
}

#[derive(Debug)]
enum WireKind {
  Stdio {
    command: String,
    args: Vec<String>,
    env: Vec<(String, String)>,
  },
  Http {
    url: String,
    headers: Vec<(String, String)>,
  },
  Unsupported {
    kind: &'static str,
  },
}

const SERVER_NAME_PATTERN_MAX: usize = 64;

const TOOL_NAME_PATTERN_MAX: usize = 48;

fn server_name_matches_pattern(name: &str, max: usize) -> bool {
  let mut chars = name.chars();
  let first = chars.next().is_some_and(|c| c.is_ascii_alphanumeric());
  let rest: String = chars.collect();
  first
    && rest
      .chars()
      .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    && rest.chars().count() < max
}

fn valid_header_name(name: &str) -> bool {
  !name.is_empty()
    && name.chars().all(|c| {
      matches!(
        c,
        '!' | '#' | '$' | '%' | '&' | '\'' | '*' | '+' | '.' | '^' | '_' | '`' | '|' | '~'
      ) || c.is_ascii_alphanumeric()
        || c == '-'
    })
}

fn valid_header_value(value: &str) -> bool {
  value
    .chars()
    .all(|c| c == '\t' || (' '..='~').contains(&c) || c as u32 >= 0x80)
}

fn entries(
  server: &str,
  label: EntryLabel,
  values: &[(String, String)],
) -> Result<Vec<(String, String)>, AcpMcpConfigError> {
  let mut result = Vec::new();
  let mut seen: HashSet<String> = HashSet::new();
  for (name, value) in values {
    if name.is_empty() {
      return Err(AcpMcpConfigError::EmptyEntryName {
        server: server.to_string(),
        label,
      });
    }
    let identity = match label {
      EntryLabel::Header => name.to_lowercase(),
      EntryLabel::Environment => name.clone(),
    };
    if seen.contains(&identity) {
      return Err(AcpMcpConfigError::DuplicateEntry {
        server: server.to_string(),
        label,
        name: name.clone(),
      });
    }
    match label {
      EntryLabel::Header => {
        if !valid_header_name(name) || !valid_header_value(value) {
          return Err(AcpMcpConfigError::InvalidHeader {
            server: server.to_string(),
          });
        }
      }
      EntryLabel::Environment => {
        if name.contains('=') || name.contains('\0') || value.contains('\0') {
          return Err(AcpMcpConfigError::InvalidEnvironmentEntry {
            server: server.to_string(),
          });
        }
      }
    }
    seen.insert(identity);
    result.push((name.clone(), value.clone()));
  }
  Ok(result)
}

fn parse_wire(server: &Value) -> Option<WireServer> {
  let object = server.as_object()?;
  let name = object.get("name")?.as_str()?.to_string();
  let server_type = object
    .get("type")
    .and_then(Value::as_str)
    .unwrap_or_default();
  if server_type == "http" || server_type == "sse" {
    let url = object.get("url")?.as_str()?.to_string();
    let headers = pair_list(object, "headers")?;
    if server_type == "http" {
      return Some(WireServer {
        name,
        kind: WireKind::Http { url, headers },
      });
    }
    return Some(WireServer {
      name,
      kind: WireKind::Unsupported { kind: "sse" },
    });
  }
  if server_type == "acp" {
    object.get("serverId").and_then(Value::as_str)?;
    return Some(WireServer {
      name,
      kind: WireKind::Unsupported { kind: "acp" },
    });
  }
  let command = object.get("command")?.as_str()?.to_string();
  let args = string_list(object, "args")?;
  let env = pair_list(object, "env")?;
  Some(WireServer {
    name,
    kind: WireKind::Stdio { command, args, env },
  })
}

fn string_list(object: &serde_json::Map<String, Value>, key: &str) -> Option<Vec<String>> {
  let list = object.get(key)?.as_array()?;
  list
    .iter()
    .map(|item| Some(item.as_str()?.to_string()))
    .collect()
}

fn pair_list(object: &serde_json::Map<String, Value>, key: &str) -> Option<Vec<(String, String)>> {
  let list = object.get(key)?.as_array()?;
  list
    .iter()
    .map(|entry| {
      let name = entry.get("name")?.as_str()?.to_string();
      let value = entry.get("value")?.as_str()?.to_string();
      Some((name, value))
    })
    .collect()
}

fn validate_http_url(server: &str, url: &str) -> Result<(), AcpMcpConfigError> {
  let Some(parsed) = parse_url(url) else {
    return Err(::core::convert::Into::into(AcpMcpConfigError::InvalidUrl {
      server: server.to_string(),
    }));
  };
  if (parsed.scheme != "http" && parsed.scheme != "https")
    || !parsed.username.is_empty()
    || parsed.password.is_some()
  {
    return Err(AcpMcpConfigError::UrlNotHttp {
      server: server.to_string(),
    });
  }
  Ok(())
}

struct ParsedUrl {
  scheme: String,
  username: String,
  password: Option<String>,
}

fn parse_url(url: &str) -> Option<ParsedUrl> {
  let (scheme, rest) = url.split_once(':')?;
  if scheme.is_empty()
    || !scheme
      .chars()
      .all(|c| c.is_ascii_alphanumeric() || c == '+' || c == '-' || c == '.')
  {
    return None;
  }
  let rest = rest.trim_start_matches("//");
  let (authority, _) = rest.split_once(['/', '?', '#']).unwrap_or((rest, ""));
  let (credentials, _) = authority.rsplit_once('@').unwrap_or(("", authority));
  let (username, password) = credentials.split_once(':').unwrap_or((credentials, ""));
  Some(ParsedUrl {
    scheme: scheme.to_lowercase(),
    username: username.to_string(),
    password: (!password.is_empty()).then(|| password.to_string()),
  })
}

pub fn resolve_acp_mcp_servers(
  servers: &[Value],
  cwd: &Path,
) -> Result<Vec<AcpMcpServerConfig>, AcpMcpConfigError> {
  let mut names: HashSet<String> = HashSet::new();
  let mut resolved = Vec::new();
  for server in servers {
    let Some(WireServer { name, kind }) = parse_wire(server) else {
      continue;
    };
    if !server_name_matches_pattern(&name, SERVER_NAME_PATTERN_MAX) {
      return Err(AcpMcpConfigError::InvalidServerName);
    }
    if !names.insert(name.clone()) {
      return Err(AcpMcpConfigError::DuplicateServerName { name });
    }
    match kind {
      WireKind::Unsupported { kind } => {
        return Err(AcpMcpConfigError::UnsupportedTransport { name, kind });
      }
      WireKind::Stdio { command, args, env } => {
        if command.is_empty() {
          return Err(AcpMcpConfigError::MissingCommand { name });
        }
        if command.contains('\0') || args.iter().any(|arg| arg.contains('\0')) {
          return Err(AcpMcpConfigError::InvalidCommand { name });
        }
        let env = entries(&name, EntryLabel::Environment, &env)?;
        resolved.push(AcpMcpServerConfig::Stdio {
          name,
          command,
          args,
          cwd: cwd.display().to_string(),
          env: env.into_iter().collect(),
        });
      }
      WireKind::Http { url, headers } => {
        validate_http_url(&name, &url)?;
        let headers = entries(&name, EntryLabel::Header, &headers)?;
        resolved.push(AcpMcpServerConfig::Http {
          name,
          url: normalize_url(&url),
          headers: headers.into_iter().collect(),
        });
      }
    }
  }
  Ok(resolved)
}

fn normalize_url(url: &str) -> String {
  match url.split_once(':') {
    Some((scheme, rest)) if !scheme.is_empty() => format!("{}:{}", scheme.to_lowercase(), rest),
    _ => url.to_string(),
  }
}

pub fn acp_mcp_tool_names(
  servers: &[AcpMcpServerConfig],
) -> Result<Vec<String>, AcpMcpToolNameError> {
  let mut names = Vec::new();
  for server in servers {
    if !server_name_matches_pattern(server.name(), TOOL_NAME_PATTERN_MAX) {
      return Err(AcpMcpToolNameError::InvalidName {
        name: server.name().to_string(),
      });
    }
    names.push(format!("mcp_list_tools_{}", server.name()));
    names.push(format!("mcp_call_{}", server.name()));
  }
  Ok(names)
}

#[cfg(test)]
#[path = "mcp_tests.rs"]
mod tests;
