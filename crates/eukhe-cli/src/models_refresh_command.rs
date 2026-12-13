//! `eukhe model refresh [<provider>...] [--json]` (also `eukhe models
//! refresh`): asks the providers' own model-listing endpoints for the
//! models they offer now and adds the ones the built-in catalog lacks to
//! the local overlay (`eukhe_core::models::refresh`). The one command that
//! fetches model lists; nothing fetches them on its own.

use std::io::IsTerminal;
use std::time::SystemTime;

use eukhe_core::models::refresh::{local_clock, refresh_models, report_lines, ProviderSelection};
use eukhe_types::models_refresh::RefreshOutcome;

use crate::public_command::{run_parsed, ArgumentError, CommandOptions};

/// How the command prints its report.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Output {
    Lines,
    Json,
}

/// The parsed invocation.
#[derive(Debug, PartialEq, Eq)]
struct RefreshCommand {
    selection: ProviderSelection,
    output: Output,
}

/// Parse the operands (providers) and `--json`.
fn parse_refresh_command(args: &[String]) -> Result<RefreshCommand, ArgumentError> {
    let options = CommandOptions::parse("model refresh", args)?;
    let output = if options.json {
        Output::Json
    } else {
        Output::Lines
    };
    let providers = options.operands;
    let selection = if providers.is_empty() {
        ProviderSelection::SignedIn
    } else {
        ProviderSelection::Named(providers)
    };
    Ok(RefreshCommand { selection, output })
}

/// Run `model refresh`; returns the process exit code.
pub fn run_models_refresh_command(args: &[String]) -> i32 {
    run_parsed("model refresh", parse_refresh_command(args), |command| {
        let agent_dir = crate::config::get_agent_dir();
        let models = crate::provider_command::load_models(&agent_dir);
        crate::provider_command::with_runtime(|runtime| {
            if command.output == Output::Lines && std::io::stderr().is_terminal() {
                eprintln!("Refreshing model lists...");
            }
            let refreshed = match runtime.block_on(refresh_models(
                &agent_dir,
                &models,
                &command.selection,
                SystemTime::now(),
            )) {
                Ok(refreshed) => refreshed,
                Err(error) => {
                    eprintln!("Error: {error:#}");
                    return 1;
                }
            };
            // A partial failure is a failed command: the report still prints (the
            // document and the lines carry each provider's outcome), and the exit
            // says so, like `usage` does. `Skipped` is a no-op, not a failure.
            let failed = any_provider_failed(&refreshed.report);
            let printed = match command.output {
                Output::Json => crate::json_out::print_json_document(&refreshed.report),
                Output::Lines => {
                    let clock = local_clock(&refreshed.report.refreshed_at);
                    for line in report_lines(&refreshed.report, &clock) {
                        println!("{line}");
                    }
                    Ok(())
                }
            };
            if let Err(error) = printed {
                eprintln!("Error: {error}");
                return 1;
            }
            i32::from(failed)
        })
    })
}

/// Whether any provider's listing request failed: the command's exit is
/// nonzero when it did, whatever the format printed.
#[must_use]
fn any_provider_failed(report: &eukhe_types::models_refresh::ModelsRefreshReport) -> bool {
    report
        .providers
        .iter()
        .any(|provider| matches!(provider.outcome, RefreshOutcome::Failed { .. }))
}

#[cfg(test)]
mod tests {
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
                    output: Output::Lines,
                }),
                Ok(RefreshCommand {
                    selection: ProviderSelection::Named(vec![
                        "openai-codex".to_owned(),
                        "anthropic".to_owned(),
                    ]),
                    output: Output::Json,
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
}
