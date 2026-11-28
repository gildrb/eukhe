//! `eukhe model list [search]`: the models catalog table. Port of
//! `cli/list-models.ts` -- the local registry's available models, fuzzy
//! search, and the provider/model/context/max-out/thinking/images table,
//! plus an `account` column marking the models the provider's own listing
//! left out at the last `eukhe model refresh`.

use eukhe_models::overlay::RefreshOverlay;
use eukhe_types::ai::AccountOffer;

use crate::mode::RunOptions;

/// Run the model-list runtime path: build the registry against the agent
/// dir and print the available models (or the no-models guidance). The TS
/// product exits 0 after listing.
pub fn run(options: &RunOptions) {
    let config = &options.config;
    let auth = eukhe_core::auth::AuthStorage::create(&config.agent_dir);
    let registry =
        eukhe_core::models::ModelRegistry::create(auth, config.agent_dir.join("models.json"));
    if !registry.diagnostics().is_empty() {
        eprintln!(
            "Warning: errors loading models.json:\n{}",
            registry.diagnostics().join("\n")
        );
    }
    if let Some(fallback) = eukhe_core::models::ModelRegistry::built_in_catalog_fallback() {
        eprintln!("Warning: {fallback}");
    }
    let models: Vec<eukhe_types::ai::Model> =
        registry.get_available().into_iter().cloned().collect();
    if models.is_empty() {
        println!("{}", no_models_available_message());
        return;
    }
    let search = options.list_models.clone().flatten();
    let mut filtered = match search {
        Some(pattern) => {
            let matched = eukhe_tui::fuzzy::fuzzy_filter(
                &models,
                &pattern,
                |model: &eukhe_types::ai::Model| format!("{} {}", model.provider, model.id),
            );
            if matched.is_empty() {
                println!("No models matching \"{pattern}\"");
                return;
            }
            matched
        }
        None => models,
    };
    filtered.sort_by(|a, b| a.provider.cmp(&b.provider).then_with(|| a.id.cmp(&b.id)));
    let overlay = eukhe_core::models::refresh::load_overlay(&config.agent_dir);
    for line in table_lines(&filtered, &overlay) {
        println!("{line}");
    }
}

/// The TS `formatNoModelsAvailableMessage`: guidance plus the bundled docs
/// paths for providers and models. Every suggestion it makes must hold in
/// the current state, so a docs file that is not installed names no path.
fn no_models_available_message() -> String {
    let docs = eukhe_core::packages::docs_path();
    let providers = docs.join("providers.md");
    let models = docs.join("models.md");
    let mut message = String::from(
        "No models available. Start an interactive session (run `eukhe`) and use /login to log into a provider via OAuth or API key.",
    );
    let mut paths = Vec::new();
    for path in [providers, models] {
        if path.is_file() {
            paths.push(format!("  {}", path.display()));
        }
    }
    if !paths.is_empty() {
        message.push_str("\nSee:");
        for line in paths {
            message.push('\n');
            message.push_str(&line);
        }
    }
    message
}

/// One table row's rendered columns.
struct Row {
    provider: String,
    model: String,
    context: String,
    max_out: String,
    thinking: String,
    images: String,
    offer: AccountOffer,
}

impl Row {
    fn from_model(model: &eukhe_types::ai::Model, offer: AccountOffer) -> Self {
        Row {
            provider: model.provider.clone(),
            model: model.id.to_string(),
            context: format_token_count(model.context_window),
            max_out: format_token_count(model.max_tokens),
            thinking: yes_no(model.reasoning),
            images: yes_no(
                model
                    .input
                    .iter()
                    .any(|input| matches!(input, eukhe_types::ai::ModelInput::Image)),
            ),
            offer,
        }
    }

    fn cells(&self) -> [&str; 7] {
        [
            &self.provider,
            &self.model,
            &self.context,
            &self.max_out,
            &self.thinking,
            &self.images,
            account_cell(self.offer),
        ]
    }
}

/// The `account` cell: `unavailable` for a model the provider's listing
/// left out, empty otherwise.
fn account_cell(offer: AccountOffer) -> &'static str {
    match offer {
        AccountOffer::NotOffered => "unavailable",
        AccountOffer::Offered | AccountOffer::NotRefreshed => "",
    }
}

fn yes_no(value: bool) -> String {
    (if value { "yes" } else { "no" }).to_string()
}

/// The TS `formatTokenCount`: `1M`/`1.0M`, `128K`/`163.8K`, plain below 1K.
pub(crate) fn format_token_count(count: u64) -> String {
    let count = count as f64;
    if count >= 1_000_000.0 {
        let millions = count / 1_000_000.0;
        if millions.fract() == 0.0 {
            format!("{millions}M")
        } else {
            format!("{millions:.1}M")
        }
    } else if count >= 1_000.0 {
        let thousands = count / 1_000.0;
        if thousands.fract() == 0.0 {
            format!("{thousands}K")
        } else {
            format!("{thousands:.1}K")
        }
    } else {
        format!("{}", count as u64)
    }
}

/// The line under a table with an `account` column.
const NOT_OFFERED_NOTE: &str =
    "unavailable: missing from this account's model list at the last \"eukhe model refresh\".";

/// The catalog table: two-space gutters and every column padded to its
/// widest value (trailing padding included, like the TS `padEnd` render),
/// on a terminal and piped alike. The `account` column and its note show
/// only when a model is unavailable for the account (`overlay`).
fn table_lines(models: &[eukhe_types::ai::Model], overlay: &RefreshOverlay) -> Vec<String> {
    const HEADERS: [&str; 7] = [
        "provider", "model", "context", "max-out", "thinking", "images", "account",
    ];
    let rows: Vec<Row> = models
        .iter()
        .map(|model| Row::from_model(model, overlay.account_offer(&model.provider, &model.id)))
        .collect();
    let marked = rows.iter().any(|row| row.offer == AccountOffer::NotOffered);
    let columns = if marked {
        HEADERS.len()
    } else {
        HEADERS.len() - 1
    };
    let mut widths = [0usize; 7];
    for (index, header) in HEADERS.iter().enumerate() {
        widths[index] = header.chars().count();
    }
    for row in &rows {
        for (index, cell) in row.cells().iter().enumerate() {
            widths[index] = widths[index].max(cell.chars().count());
        }
    }
    let line = |cells: [&str; 7]| -> String {
        cells[..columns]
            .iter()
            .zip(widths)
            .map(|(cell, width)| pad_end(cell, width))
            .collect::<Vec<_>>()
            .join("  ")
    };
    let note = marked.then(|| ["", NOT_OFFERED_NOTE].map(str::to_owned));
    std::iter::once(line(HEADERS))
        .chain(rows.iter().map(|row| line(row.cells())))
        .chain(note.into_iter().flatten())
        .collect()
}

pub(crate) fn pad_end(value: &str, width: usize) -> String {
    let len = value.chars().count();
    if len >= width {
        value.to_string()
    } else {
        format!("{value}{}", " ".repeat(width - len))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn token_count_formats() {
        assert_eq!(format_token_count(100), "100");
        assert_eq!(format_token_count(128_000), "128K");
        assert_eq!(format_token_count(163_840), "163.8K");
        assert_eq!(format_token_count(1_310_720), "1.3M");
        assert_eq!(format_token_count(1_000_000), "1M");
        assert_eq!(format_token_count(4_000), "4K");
    }

    #[test]
    fn pad_end_pads_to_width() {
        assert_eq!(pad_end("yes", 6), "yes   ");
        assert_eq!(pad_end("images", 6), "images");
    }

    fn codex_model(id: &str) -> eukhe_types::ai::Model {
        serde_json::from_value(serde_json::json!({
            "id": id,
            "name": id,
            "api": "openai-codex-responses",
            "provider": "openai-codex",
            "baseUrl": "https://chatgpt.com/backend-api",
            "reasoning": true,
            "input": ["text", "image"],
            "cost": {"input": 5, "output": 30, "cacheRead": 0.5, "cacheWrite": 0},
            "contextWindow": 272_000,
            "maxTokens": 128_000,
        }))
        .expect("a model")
    }

    #[test]
    fn models_the_account_listing_left_out_read_unavailable() {
        let models = [codex_model("gpt-6-luna"), codex_model("gpt-6-sol")];
        let refreshed: RefreshOverlay = serde_json::from_value(serde_json::json!({
            "refreshedAt": "2026-11-16T00:56:50.550Z",
            "providers": {},
            "offered": { "openai-codex": ["gpt-6-luna", "gpt-5.6-luna"] },
        }))
        .expect("an overlay");
        assert_eq!(
            (
                table_lines(&models, &refreshed),
                table_lines(&models, &RefreshOverlay::default()),
            ),
            (
                vec![
                    "provider      model       context  max-out  thinking  images  account    "
                        .to_owned(),
                    format!(
                        "openai-codex  gpt-6-luna  272K     128K     yes       yes     {:11}",
                        ""
                    ),
                    "openai-codex  gpt-6-sol   272K     128K     yes       yes     unavailable"
                        .to_owned(),
                    String::new(),
                    NOT_OFFERED_NOTE.to_owned(),
                ],
                vec![
                    "provider      model       context  max-out  thinking  images".to_owned(),
                    "openai-codex  gpt-6-luna  272K     128K     yes       yes   ".to_owned(),
                    "openai-codex  gpt-6-sol   272K     128K     yes       yes   ".to_owned(),
                ],
            )
        );
    }
}
