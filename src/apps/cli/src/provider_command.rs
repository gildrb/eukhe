use eukhe_ai::capabilities::{Capabilities, Capability, ListedModel, Support};
use eukhe_ai::models::Models;
use eukhe_core::providers::auth::AuthStorage;
use eukhe_core::providers::models::refresh::{live_listing, LiveListing};

use crate::json_out::Format;
use crate::list_models::format_token_count;
use crate::public_command::{parse_subcommand, run_parsed, ArgumentError};
use crate::table::{format_pad_end_table, pad_end};

#[derive(Debug, PartialEq, Eq)]
enum Selection {
  Every,
  Named(String),
}

#[derive(Debug, PartialEq, Eq)]
enum ProviderCommand {
  Caps {
    selection: Selection,
    output: Format,
  },
  Models {
    provider: String,
    output: Format,
  },
  Accounts {
    output: Format,
  },
  Logout {
    provider: String,
    account: Option<String>,
  },
}

#[derive(Debug, thiserror::Error)]
#[error("Couldn't find provider {0} in the catalog. The providers with chat models:\n    eukhe provider caps")]
struct UnknownProvider(String);

fn parse_provider_command(args: &[String]) -> Result<ProviderCommand, ArgumentError> {
  let (spec, options) = parse_subcommand("provider", args)?;
  let output = Format::of(options.json);
  let mut operands = options.operands;
  match (spec.path[1], operands.len()) {
    ("caps", 0 | 1) => Ok(ProviderCommand::Caps {
      selection: operands.pop().map_or(Selection::Every, Selection::Named),
      output,
    }),
    ("models", 1) => Ok(ProviderCommand::Models {
      provider: operands.remove(0),
      output,
    }),
    ("accounts", 0) => Ok(ProviderCommand::Accounts { output }),
    ("logout", 1..) if !options.json => Ok(ProviderCommand::Logout {
      provider: operands.remove(0),
      account: (!operands.is_empty()).then(|| operands.join(" ")),
    }),
    _ => Err(ArgumentError::Usage(spec.usage)),
  }
}

pub fn run_provider_command(args: &[String]) -> i32 {
  run_parsed(
    "provider",
    parse_provider_command(args),
    |command| match command {
      ProviderCommand::Caps { selection, output } => {
        let models = load_models(&crate::config::get_agent_dir());
        print_rows(
          output,
          capability_rows(&models, &selection),
          render_capabilities,
        )
      }
      ProviderCommand::Models { provider, output } => run_models(&provider, output),
      ProviderCommand::Accounts { output } => run_accounts(output),
      ProviderCommand::Logout { provider, account } => run_logout(&provider, account.as_deref()),
    },
  )
}

pub(crate) fn load_models(agent_dir: &std::path::Path) -> Models {
  let loaded = eukhe_core::session::create_models(agent_dir);
  crate::config::warn_model_diagnostics(&loaded.diagnostics);
  let models = loaded.models;
  eukhe_core::budget::wrap_models_with_budget(
    &models,
    &eukhe_core::budget::BudgetGate::daemon(agent_dir),
  );
  models
}

pub(crate) fn with_runtime(run: impl FnOnce(&tokio::runtime::Runtime) -> i32) -> i32 {
  let Ok(runtime) = crate::public_command::current_thread_runtime() else {
    eprintln!("Error: could not start the provider runtime.");
    return 1;
  };
  run(&runtime)
}

fn run_accounts(output: Format) -> i32 {
  let agent_dir = crate::config::get_agent_dir();
  let auth = AuthStorage::create(&agent_dir);
  if let Some(error) = auth.load_error() {
    eprintln!(
      "Error: {} could not be loaded: {error}",
      agent_dir
        .join(eukhe_core::providers::auth::AUTH_FILE_NAME)
        .display()
    );
    return 1;
  }
  let stored = crate::provider_accounts::stored_accounts(&auth);
  match output {
    Format::Json => crate::json_out::print_result(&crate::provider_accounts::listing_json(&stored)),
    Format::Text => {
      let listing = crate::provider_accounts::listing(
        &stored,
        crate::util_time::now_ms(),
        &eukhe_daemon::limits_text::local_clock,
      );
      println!(
        "{}",
        eukhe_tui::provider_auth::accounts_text(&listing, &std::collections::BTreeMap::new())
      );
      0
    }
  }
}

fn run_logout(provider: &str, account: Option<&str>) -> i32 {
  crate::public_command::report_auth_outcome(
    crate::provider_accounts::logout(&crate::config::get_agent_dir(), provider, account),
    None,
  )
}

fn capability_rows(
  models: &Models,
  selection: &Selection,
) -> Result<Vec<Capabilities>, UnknownProvider> {
  match selection {
    Selection::Named(id) => {
      let rows = models.provider_capabilities(id);
      if rows.is_empty() {
        return Err(UnknownProvider(id.clone()));
      }
      Ok(rows)
    }
    Selection::Every => {
      let mut ids: Vec<String> = models
        .get_providers()
        .iter()
        .map(|provider| provider.id.clone())
        .collect();
      ids.sort();
      Ok(
        ids
          .iter()
          .flat_map(|id| models.provider_capabilities(id))
          .collect(),
      )
    }
  }
}

fn print_rows<T: serde::Serialize, E: std::fmt::Display>(
  output: Format,
  rows: Result<Vec<T>, E>,
  table: fn(&[T]) -> String,
) -> i32 {
  let rows = match rows {
    Ok(rows) => rows,
    Err(error) => return crate::public_command::fail(error),
  };
  match output {
    Format::Json => crate::json_out::print_result(&rows),
    Format::Text => {
      println!("{}", table(&rows));
      0
    }
  }
}

fn render_capabilities(rows: &[Capabilities]) -> String {
  let width = Capability::ALL
    .iter()
    .map(|capability| capability.as_str().chars().count())
    .max()
    .unwrap_or(0);
  rows
    .iter()
    .map(|row| {
      let header = format!("{}  {}  {}", row.provider, row.api, row.base_url);
      let lines = row.entries.iter().map(|entry| {
        let support = match entry.support {
          Support::Native { dialect, endpoint } => format!("{dialect}: {endpoint}"),
          Support::Unsupported => "unsupported".to_string(),
        };
        format!("  {}  {support}", pad_end(entry.capability.as_str(), width))
      });
      std::iter::once(header)
        .chain(lines)
        .collect::<Vec<_>>()
        .join("\n")
    })
    .collect::<Vec<_>>()
    .join("\n\n")
}

fn run_models(provider: &str, output: Format) -> i32 {
  let agent_dir = crate::config::get_agent_dir();
  let models = load_models(&agent_dir);
  let chat_models = models.get_models(Some(provider));
  if chat_models.is_empty() {
    eprintln!("Error: {}", UnknownProvider(provider.to_owned()));
    return 1;
  }
  let Some(model) = chat_models.into_iter().find(|model| {
    matches!(
      models.capabilities(model).support(Capability::ListModels),
      Support::Native { .. }
    )
  }) else {
    eprintln!("Error: Provider {provider} does not offer model listing (list_models).");
    return 1;
  };
  with_runtime(|runtime| {
    let listed = match runtime.block_on(live_listing(&agent_dir, &models, &model)) {
      LiveListing::Listed { models, warning } => {
        if let Some(warning) = warning {
          eprintln!("Warning: {provider}: {warning}");
        }
        Ok(models)
      }
      LiveListing::Failed(error) => Err(error),
    };
    print_rows(output, listed, render_listing)
  })
}

fn render_listing(listed: &[ListedModel]) -> String {
  const HEADERS: [&str; 4] = ["id", "name", "context", "max-out"];
  let tokens = |count: Option<u64>| count.map_or_else(|| "-".to_string(), format_token_count);
  let rows: Vec<[String; 4]> = listed
    .iter()
    .map(|model| {
      [
        model.id.clone(),
        model.name.clone().unwrap_or_else(|| "-".to_string()),
        tokens(model.context_window),
        tokens(model.max_output_tokens),
      ]
    })
    .collect();
  format_pad_end_table(&HEADERS, &rows)
}

#[cfg(test)]
#[path = "provider_command_tests.rs"]
mod tests;
