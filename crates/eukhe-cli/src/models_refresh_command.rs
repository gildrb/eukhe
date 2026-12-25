use std::io::IsTerminal;
use std::time::SystemTime;

use eukhe_core::models::refresh::{local_clock, refresh_models, report_lines, ProviderSelection};
use eukhe_types::models_refresh::RefreshOutcome;

use crate::json_out::Format;
use crate::public_command::{run_parsed, ArgumentError, CommandOptions};

/// The parsed invocation.
#[derive(Debug, PartialEq, Eq)]
struct RefreshCommand {
  selection: ProviderSelection,
  output: Format,
}

/// Parse the operands (providers) and `--json`.
fn parse_refresh_command(args: &[String]) -> Result<RefreshCommand, ArgumentError> {
  let options = CommandOptions::parse("model refresh", args)?;
  let output = Format::of(options.json);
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
      if command.output == Format::Text && std::io::stderr().is_terminal() {
        eprintln!("Refreshing model lists...");
      }
      let refreshed = match runtime.block_on(refresh_models(
        &agent_dir,
        &models,
        &command.selection,
        SystemTime::now(),
      )) {
        Ok(refreshed) => refreshed,
        Err(error) => return crate::public_command::fail(error),
      };
      let failed = any_provider_failed(&refreshed.report);
      let printed = match command.output {
        Format::Json => crate::json_out::print_json_document(&refreshed.report),
        Format::Text => {
          let clock = local_clock(&refreshed.report.refreshed_at);
          for line in report_lines(&refreshed.report, &clock) {
            println!("{line}");
          }
          Ok(())
        }
      };
      if let Err(error) = printed {
        return crate::public_command::fail(error);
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
#[path = "models_refresh_command_tests.rs"]
mod tests;
