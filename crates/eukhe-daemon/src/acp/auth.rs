use serde_json::{json, Value};

use super::jsonrpc;

/// The ACP "authentication required" error code.
pub(super) const AUTH_REQUIRED: i64 = -32000;
/// The method a client confirms with `authenticate` once the user logged in.
pub(super) const AGENT_METHOD_ID: &str = "eukhe-login";
/// The method a terminal-capable client runs as `eukhe` in a terminal.
pub(super) const TERMINAL_METHOD_ID: &str = "eukhe-terminal-login";
/// The command that logs in, then the command typed in eukhe's terminal UI.
const LOGIN_COMMAND: &str = "eukhe login <provider>";
const LOGIN_SLASH_COMMAND: &str = "/login";
const INSTRUCTIONS: &str = "Run `eukhe login <provider>` in a terminal (`eukhe login` lists the providers), or type /login in eukhe, then start the session again.";

/// Whether the client runs terminal login methods
/// (`clientCapabilities.auth.terminal`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum TerminalLogin {
  #[default]
  Unsupported,
  Supported,
}

impl TerminalLogin {
  /// The client's capability from its `initialize` params.
  pub(super) fn of_initialize(params: &Value) -> TerminalLogin {
    if params["clientCapabilities"]["auth"]["terminal"] == json!(true) {
      TerminalLogin::Supported
    } else {
      TerminalLogin::Unsupported
    }
  }
}

/// The `authMethods`: the agent method always, the terminal method for a
/// client that runs one.
pub(super) fn auth_methods(terminal: TerminalLogin) -> Value {
  let agent = json!({
      "id": AGENT_METHOD_ID,
      "name": "Log in to a model provider",
      "description": INSTRUCTIONS,
  });
  match terminal {
    TerminalLogin::Unsupported => json!([agent]),
    TerminalLogin::Supported => json!([agent, {
        "type": "terminal",
        "id": TERMINAL_METHOD_ID,
        "name": "Log in in a terminal",
        "description": "Opens eukhe; type /login and pick a model provider, then quit. Outside the client: `eukhe login <provider>`.",
        "args": [],
    }]),
  }
}

/// The answer to a request that needs a logged-in model provider.
pub(super) fn auth_required(id: &Value, terminal: TerminalLogin) -> Value {
  jsonrpc::error_response(
    id,
    AUTH_REQUIRED,
    "Authentication required",
    Some(&json!({
        "login": {
            "command": LOGIN_COMMAND,
            "slashCommand": LOGIN_SLASH_COMMAND,
            "instructions": INSTRUCTIONS,
        },
        "authMethods": auth_methods(terminal),
    })),
  )
}

/// Whether `method_id` names an advertised method.
pub(super) fn is_method(method_id: &str) -> bool {
  method_id == AGENT_METHOD_ID || method_id == TERMINAL_METHOD_ID
}

#[cfg(test)]
#[path = "auth_tests.rs"]
mod tests;
