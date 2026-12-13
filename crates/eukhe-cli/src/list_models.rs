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
    crate::config::warn_model_diagnostics(registry.diagnostics());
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
    println!("{}", table_text(&filtered, &overlay));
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
fn table_text(models: &[eukhe_types::ai::Model], overlay: &RefreshOverlay) -> String {
    const HEADERS: [&str; 7] = [
        "provider", "model", "context", "max-out", "thinking", "images", "account",
    ];
    let marked = models
        .iter()
        .any(|model| overlay.account_offer(&model.provider, &model.id) == AccountOffer::NotOffered);
    let rows: Vec<[String; 7]> = models
        .iter()
        .map(|model| row_cells(model, overlay.account_offer(&model.provider, &model.id)))
        .collect();
    let table = if marked {
        crate::table::format_table(&HEADERS, &rows)
    } else {
        // Without an unavailable model the `account` column and its note
        // are absent, not empty.
        let headers: [&str; 6] = std::array::from_fn(|column| HEADERS[column]);
        let rows: Vec<[&str; 6]> = rows
            .iter()
            .map(|row| std::array::from_fn(|column| row[column].as_str()))
            .collect();
        crate::table::format_table(&headers, &rows)
    };
    if marked {
        format!("{table}\n\n{NOT_OFFERED_NOTE}")
    } else {
        table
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
                table_text(&models, &refreshed),
                table_text(&models, &RefreshOverlay::default()),
            ),
            (
                [
                    "provider      model       context  max-out  thinking  images  account    ",
                    &format!(
                        "openai-codex  gpt-6-luna  272K     128K     yes       yes     {:11}",
                        ""
                    ),
                    "openai-codex  gpt-6-sol   272K     128K     yes       yes     unavailable",
                    "",
                    NOT_OFFERED_NOTE,
                ]
                .join("\n"),
                [
                    "provider      model       context  max-out  thinking  images",
                    "openai-codex  gpt-6-luna  272K     128K     yes       yes   ",
                    "openai-codex  gpt-6-sol   272K     128K     yes       yes   ",
                ]
                .join("\n"),
            )
        );
    }
}
