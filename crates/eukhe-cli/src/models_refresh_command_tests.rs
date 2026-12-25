use super::*;
use eukhe_types::models_refresh::{AddedModel, ProviderRefresh, SkipReason};

#[test]
fn a_failed_provider_listing_fails_the_command() {
  let report = eukhe_types::models_refresh::ModelsRefreshReport {
    refreshed_at: "2026-01-01T00:00:00Z".to_owned(),
    providers: vec![
      ProviderRefresh {
        provider: "anthropic".to_owned(),
        outcome: RefreshOutcome::Refreshed {
          added: Vec::<AddedModel>::new(),
          known: 3,
        },
      },
      ProviderRefresh {
        provider: "openai".to_owned(),
        outcome: RefreshOutcome::Failed {
          error: "connection refused".to_owned(),
        },
      },
    ],
  };
  assert!(any_provider_failed(&report));
}

#[test]
fn skips_are_not_failures() {
  let report = eukhe_types::models_refresh::ModelsRefreshReport {
    refreshed_at: "2026-01-01T00:00:00Z".to_owned(),
    providers: vec![ProviderRefresh {
      provider: "faux".to_owned(),
      outcome: RefreshOutcome::Skipped {
        reason: SkipReason::NoListingEndpoint,
      },
    }],
  };
  assert!(!any_provider_failed(&report));
}

fn arg(words: &[&str]) -> Vec<String> {
  words.iter().map(ToString::to_string).collect()
}

#[test]
fn parses_providers_and_json() {
  assert_eq!(
    (
      parse_refresh_command(&arg(&[])),
      parse_refresh_command(&arg(&["openai-codex", "--json", "anthropic"])),
      parse_refresh_command(&arg(&["--yaml"])),
    ),
    (
      Ok(RefreshCommand {
        selection: ProviderSelection::SignedIn,
        output: Format::Text,
      }),
      Ok(RefreshCommand {
        selection: ProviderSelection::Named(vec![
          "openai-codex".to_owned(),
          "anthropic".to_owned(),
        ]),
        output: Format::Json,
      }),
      Err(ArgumentError::UnknownOption("--yaml".to_owned())),
    )
  );
}

#[test]
fn models_is_the_model_command() {
  assert_eq!(
    (
      crate::public_command::with_command_alias(arg(&["models", "refresh"])),
      crate::public_command::with_command_alias(arg(&["help", "models", "refresh"])),
      crate::public_command::with_command_alias(arg(&["models-x"])),
      crate::public_command::with_command_alias(arg(&["tiny", "list"])),
    ),
    (
      arg(&["model", "refresh"]),
      arg(&["help", "model", "refresh"]),
      arg(&["models-x"]),
      arg(&["tiny-models", "list"]),
    )
  );
}
