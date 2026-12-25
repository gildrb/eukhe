use eukhe_ai::capabilities::{CapabilitySupport, Dialect};

use super::*;

fn arg(words: &[&str]) -> Vec<String> {
  words.iter().map(ToString::to_string).collect()
}

#[test]
fn parses_caps_and_models() {
  assert_eq!(
    parse_provider_command(&arg(&["caps"])),
    Ok(ProviderCommand::Caps {
      selection: Selection::Every,
      output: Format::Text,
    })
  );
  assert_eq!(
    parse_provider_command(&arg(&["caps", "llama-cpp", "--json"])),
    Ok(ProviderCommand::Caps {
      selection: Selection::Named("llama-cpp".to_string()),
      output: Format::Json,
    })
  );
  assert_eq!(
    parse_provider_command(&arg(&["models", "anthropic"])),
    Ok(ProviderCommand::Models {
      provider: "anthropic".to_string(),
      output: Format::Text,
    })
  );
  assert_eq!(
    parse_provider_command(&arg(&["models", "--json", "openai"])),
    Ok(ProviderCommand::Models {
      provider: "openai".to_string(),
      output: Format::Json,
    })
  );
}

#[test]
fn parses_accounts_and_logout() {
  assert_eq!(
    [
      parse_provider_command(&arg(&["accounts"])),
      parse_provider_command(&arg(&["accounts", "--json"])),
      parse_provider_command(&arg(&["logout", "openai"])),
      parse_provider_command(&arg(&["logout", "openai", "2"])),
      parse_provider_command(&arg(&["logout", "anthropic", "a@x.com", "[org-1]"])),
      parse_provider_command(&arg(&["accounts", "openai"])),
      parse_provider_command(&arg(&["logout"])),
      parse_provider_command(&arg(&["logout", "openai", "--json"])),
    ],
    [
      Ok(ProviderCommand::Accounts {
        output: Format::Text,
      }),
      Ok(ProviderCommand::Accounts {
        output: Format::Json,
      }),
      Ok(ProviderCommand::Logout {
        provider: "openai".to_string(),
        account: None,
      }),
      Ok(ProviderCommand::Logout {
        provider: "openai".to_string(),
        account: Some("2".to_string()),
      }),
      Ok(ProviderCommand::Logout {
        provider: "anthropic".to_string(),
        account: Some("a@x.com [org-1]".to_string()),
      }),
      Err(ArgumentError::Usage("provider accounts [--json]")),
      Err(ArgumentError::Usage(
        "provider logout <provider> [n|identity]"
      )),
      Err(ArgumentError::Usage(
        "provider logout <provider> [n|identity]"
      )),
    ]
  );
}

#[test]
fn rejects_missing_and_unknown_arguments() {
  assert_eq!(
    parse_provider_command(&arg(&[])),
    Err(ArgumentError::Missing("provider"))
  );
  assert_eq!(
    parse_provider_command(&arg(&["model"])).map_err(|error| error.to_string()),
    Err("Unknown provider command: model (did you mean \"models\"?)".to_string())
  );
  assert_eq!(
    parse_provider_command(&arg(&["models"])).map_err(|error| error.to_string()),
    Err("Usage: eukhe provider models <provider> [--json]".to_string())
  );
  assert_eq!(
    parse_provider_command(&arg(&["caps", "a", "b"])).map_err(|error| error.to_string()),
    Err("Usage: eukhe provider caps [<provider>] [--json]".to_string())
  );
  assert_eq!(
    parse_provider_command(&arg(&["caps", "--yaml"])),
    Err(ArgumentError::UnknownOption("--yaml".to_string()))
  );
}

fn entry(capability: Capability, support: Support) -> CapabilitySupport {
  CapabilitySupport {
    capability,
    support,
  }
}

#[test]
fn renders_a_capability_table() {
  let rows = vec![
    Capabilities {
      provider: "llama-cpp".to_string(),
      api: "openai-completions".to_string(),
      base_url: "http://127.0.0.1:8080/v1".to_string(),
      entries: vec![
        entry(
          Capability::CountTokens,
          Support::Native {
            dialect: Dialect::LlamaCpp,
            endpoint: "POST /apply-template, POST /tokenize",
          },
        ),
        entry(
          Capability::ListModels,
          Support::Native {
            dialect: Dialect::OpenAi,
            endpoint: "GET /v1/models",
          },
        ),
        entry(Capability::GenerateImage, Support::Unsupported),
      ],
    },
    Capabilities {
      provider: "x".to_string(),
      api: "anthropic-messages".to_string(),
      base_url: "https://x.test".to_string(),
      entries: vec![entry(Capability::Usage, Support::Unsupported)],
    },
  ];
  assert_eq!(
    render_capabilities(&rows),
    "llama-cpp  openai-completions  http://127.0.0.1:8080/v1\n\
             \x20 count_tokens    llama-cpp: POST /apply-template, POST /tokenize\n\
             \x20 list_models     openai: GET /v1/models\n\
             \x20 generate_image  unsupported\n\
             \n\
             x  anthropic-messages  https://x.test\n\
             \x20 usage           unsupported"
  );
}

#[test]
fn renders_a_model_listing() {
  let listed = vec![
    ListedModel {
      id: "claude-sonnet-4-5".to_string(),
      name: Some("Claude Sonnet 4.5".to_string()),
      context_window: Some(200_000),
      max_output_tokens: Some(64_000),
      ..ListedModel::default()
    },
    ListedModel {
      id: "qwen3-8b".to_string(),
      name: None,
      context_window: None,
      max_output_tokens: None,
      ..ListedModel::default()
    },
  ];
  assert_eq!(
    render_listing(&listed),
    "id                 name               context  max-out\n\
             claude-sonnet-4-5  Claude Sonnet 4.5  200K     64K\n\
             qwen3-8b           -                  -        -"
  );
}
