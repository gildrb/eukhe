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
fn provider_models_preserves_listing_order_and_missing_metadata() {
  let rows = [
    ListedModel {
      id: "z".to_owned(),
      context_window: Some(128_000),
      ..ListedModel::default()
    },
    ListedModel {
      id: "a".to_owned(),
      name: Some("A".to_owned()),
      max_output_tokens: Some(8_000),
      ..ListedModel::default()
    },
  ];
  assert_eq!(
    render_listing(&rows),
    "id  name  context  max-out\nz   -     128K     -\na   A     -        8K"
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
