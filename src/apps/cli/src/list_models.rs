use eukhe_models::overlay::RefreshOverlay;
use eukhe_types::ai::AccountOffer;

use crate::mode::RunOptions;

pub fn run(options: &RunOptions) {
  let config = &options.config;
  let auth = eukhe_core::providers::auth::AuthStorage::create(&config.agent_dir);
  let registry = eukhe_core::providers::models::ModelRegistry::create(
    auth,
    config.agent_dir.join("models.json"),
  );
  crate::config::warn_model_diagnostics(registry.diagnostics());
  if let Some(fallback) = eukhe_core::providers::models::ModelRegistry::built_in_catalog_fallback()
  {
    eprintln!("Warning: {fallback}");
  }
  let models: Vec<eukhe_types::ai::Model> = registry.get_available().into_iter().cloned().collect();
  if models.is_empty() {
    println!("{}", no_models_available_message());
    return;
  }
  let search = options.list_models.clone().flatten();
  let mut filtered = match search {
    Some(pattern) => {
      let matched =
        eukhe_tui::fuzzy::fuzzy_filter(&models, &pattern, |model: &eukhe_types::ai::Model| {
          format!("{} {}", model.provider, model.id)
        });
      if matched.is_empty() {
        println!("No models matching \"{pattern}\"");
        return;
      }
      matched
    }
    None => models,
  };
  filtered.sort_by(|a, b| a.provider.cmp(&b.provider).then_with(|| a.id.cmp(&b.id)));
  let overlay = eukhe_core::providers::models::refresh::load_overlay(&config.agent_dir);
  println!("{}", table_text(&filtered, &overlay));
}

fn no_models_available_message() -> String {
  let docs = eukhe_core::resources::packages::docs_path();
  let providers = docs.join("providers.md");
  let models = docs.join("models.md");
  let mut message = String::from(
        "No models available. Start an interactive session (run `eukhe`) and use /login to log into a provider via OAuth or API key.",
    );
  let paths: Vec<String> = [providers, models]
    .into_iter()
    .filter(|path| path.is_file())
    .map(|path| format!("  {}", path.display()))
    .collect();
  if !paths.is_empty() {
    message.push_str("\nSee:\n");
    message.push_str(&paths.join("\n"));
  }
  message
}

fn row_cells(model: &eukhe_types::ai::Model, offer: AccountOffer) -> [String; 7] {
  [
    model.provider.clone(),
    model.id.to_string(),
    format_token_count(model.context_window),
    format_token_count(model.max_tokens),
    yes_no(model.reasoning),
    yes_no(
      model
        .input
        .iter()
        .any(|input| matches!(input, eukhe_types::ai::ModelInput::Image)),
    ),
    account_cell(offer).to_owned(),
  ]
}

fn account_cell(offer: AccountOffer) -> &'static str {
  match offer {
    AccountOffer::NotOffered => "not listed",
    AccountOffer::Offered | AccountOffer::NotRefreshed => "",
  }
}

fn yes_no(value: bool) -> String {
  (if value { "yes" } else { "no" }).to_string()
}

pub(crate) fn format_token_count(count: u64) -> String {
  let count = count as f64;
  if count >= 1_000_000.0 {
    format_scaled(count / 1_000_000.0, "M")
  } else if count >= 1_000.0 {
    format_scaled(count / 1_000.0, "K")
  } else {
    format!("{}", count as u64)
  }
}

fn format_scaled(scaled: f64, suffix: &str) -> String {
  if scaled.fract() == 0.0 {
    format!("{scaled}{suffix}")
  } else {
    format!("{scaled:.1}{suffix}")
  }
}

const NOT_OFFERED_NOTE: &str =
  "not listed: absent from the last provider refresh. You can still select this model.";

fn table_text(models: &[eukhe_types::ai::Model], overlay: &RefreshOverlay) -> String {
  const HEADERS: [&str; 7] = [
    "provider", "model", "context", "max-out", "thinking", "images", "listing",
  ];
  let marked = models
    .iter()
    .any(|model| overlay.account_offer(&model.provider, &model.id) == AccountOffer::NotOffered);
  let rows: Vec<[String; 7]> = models
    .iter()
    .map(|model| row_cells(model, overlay.account_offer(&model.provider, &model.id)))
    .collect();
  if marked {
    let table = crate::table::format_table(&HEADERS, &rows);
    format!("{table}\n\n{NOT_OFFERED_NOTE}")
  } else {
    let headers: [&str; 6] = std::array::from_fn(|column| HEADERS[column]);
    let rows: Vec<[&str; 6]> = rows
      .iter()
      .map(|row| std::array::from_fn(|column| row[column].as_str()))
      .collect();
    crate::table::format_table(&headers, &rows)
  }
}

#[cfg(test)]
#[path = "list_models_tests.rs"]
mod tests;
