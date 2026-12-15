//! Transport pinning — the security invariant of the catalog.
//!
//! Ported from `parseProviderModelCatalog` in
//! `provider-model-catalog.ts`: every catalog model must match a compiled
//! `(provider, api, baseUrl)` tuple. Non-matching entries drop silently;
//! request headers come from the compiled transport templates
//! (`template?.headers ?? transport.headers`), never from catalog data.

use std::collections::{BTreeMap, HashMap};

use crate::schema::{parse_model_catalog, InvalidEntries, ModelCatalogError};
use crate::Model;

/// A template's request headers.
type TemplateHeaders = Option<BTreeMap<String, String>>;

/// The compiled `(provider, api, baseUrl)` template tables for pinning.
#[derive(Clone, Default)]
pub struct PinnedTemplates {
    /// `(provider, api, baseUrl)` -> transport template headers.
    transports: HashMap<String, HashMap<String, HashMap<String, TemplateHeaders>>>,
    /// `(provider, id)` -> exact model template headers.
    exact: HashMap<String, HashMap<String, TemplateHeaders>>,
}

impl PinnedTemplates {
    /// Index the compiled catalog plus the header-less
    /// [`SUPPLEMENTAL_TRANSPORTS`](crate::transports::SUPPLEMENTAL_TRANSPORTS)
    /// (production use).
    #[must_use]
    pub fn from_compiled() -> Self {
        let compiled = Self::index(crate::transports::compiled_models());
        crate::transports::SUPPLEMENTAL_TRANSPORTS.into_iter().fold(
            compiled,
            |mut pinned, (provider, api, base_url)| {
                // A supplemental tuple never replaces a compiled one.
                pinned
                    .transports
                    .entry(provider.to_owned())
                    .or_default()
                    .entry(api.to_owned())
                    .or_default()
                    .entry(base_url.to_owned())
                    .or_insert(None);
                pinned
            },
        )
    }

    /// Index an arbitrary template list (tests).
    pub fn from_models<I: IntoIterator<Item = Model>>(models: I) -> Self {
        let models: Vec<Model> = models.into_iter().collect();
        Self::index(&models)
    }

    /// The tables of `models`, in order: a later model with the same
    /// `(provider, api, baseUrl)` or `(provider, id)` replaces an earlier one.
    fn index<'a>(models: impl IntoIterator<Item = &'a Model>) -> Self {
        models
            .into_iter()
            .fold(Self::default(), |mut pinned, model| {
                pinned
                    .transports
                    .entry(model.provider.clone())
                    .or_default()
                    .entry(model.api.as_str().to_owned())
                    .or_default()
                    .insert(model.base_url.clone(), model.headers.clone());
                pinned
                    .exact
                    .entry(model.provider.clone())
                    .or_default()
                    .insert(model.id.to_string(), model.headers.clone());
                pinned
            })
    }
}

/// No catalog entry pins to a compiled transport: the catalog carried
/// nothing this client supports.
#[derive(Debug, thiserror::Error)]
#[error("Catalog has no models supported by this client")]
pub struct NoSupportedModels;

/// Why a provider catalog payload yields no models.
#[derive(Debug, thiserror::Error)]
pub enum ProviderCatalogError {
    /// The payload fails schema parsing.
    #[error(transparent)]
    Catalog(#[from] ModelCatalogError),
    /// No entry pins to a compiled transport.
    #[error(transparent)]
    NoSupportedModels(#[from] NoSupportedModels),
}

/// Catalog data can select installed transports, but cannot change where
/// credentials are sent: parse the payload with skip-invalid semantics and
/// keep only entries whose `(provider, api, baseUrl)` matches a compiled
/// tuple. `Err` means the catalog carried nothing this client supports.
///
/// # Errors
///
/// Fails when the payload fails schema parsing (unsupported schema version,
/// invalid model count, duplicates) or when no entry pins to a compiled
/// transport.
pub fn parse_provider_model_catalog(
    payload: &serde_json::Value,
    templates: &PinnedTemplates,
) -> Result<Vec<Model>, ProviderCatalogError> {
    let catalog = parse_model_catalog(payload, InvalidEntries::SkipInvalid)?;
    Ok(pin_catalog_models(catalog.models, templates)?)
}

/// Pin an already-parsed catalog's models to compiled transports.
///
/// # Errors
///
/// Fails when no entry pins to a compiled transport: the catalog carried
/// nothing this client supports.
pub fn pin_catalog_models(
    catalog_models: Vec<Model>,
    templates: &PinnedTemplates,
) -> Result<Vec<Model>, NoSupportedModels> {
    let mut models = Vec::with_capacity(catalog_models.len());
    for model in catalog_models {
        let Some(transport) = templates
            .transports
            .get(model.provider.as_str())
            .and_then(|apis| apis.get(model.api.as_str()))
            .and_then(|base_urls| base_urls.get(model.base_url.as_str()))
        else {
            // Non-matching tuples drop silently: the catalog can never
            // introduce a transport.
            continue;
        };
        let exact = templates
            .exact
            .get(model.provider.as_str())
            .and_then(|models| models.get(model.id.as_ref()));
        let mut pinned = model;
        pinned.headers = exact.and_then(Clone::clone).or_else(|| transport.clone());
        models.push(pinned);
    }
    if models.is_empty() {
        return Err(NoSupportedModels);
    }
    Ok(models)
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use serde_json::json;
    use std::collections::BTreeMap;

    fn compiled_fixture() -> PinnedTemplates {
        let mut headers = BTreeMap::new();
        headers.insert("User-Agent".to_string(), "cli/1".to_string());
        let mut exact_headers = BTreeMap::new();
        exact_headers.insert("User-Agent".to_string(), "special/2".to_string());
        let entry = |id: &str,
                     api: &str,
                     provider: &str,
                     base_url: &str,
                     headers: Option<BTreeMap<String, String>>| {
            Model {
                id: id.into(),
                name: id.into(),
                api: api.into(),
                provider: provider.into(),
                base_url: base_url.into(),
                reasoning: false,
                thinking_level_map: None,
                input: vec![],
                cost: eukhe_types::ai::ModelCost {
                    input: 0.0.into(),
                    output: 0.0.into(),
                    cache_read: 0.0.into(),
                    cache_write: 0.0.into(),
                },
                context_window: 1,
                max_tokens: 1,
                max_tokens_explicit: false,
                featured: None,
                headers,
                compat: None,
                int: None,
                tps: None,
            }
        };
        PinnedTemplates::from_models(vec![
            entry(
                "known",
                "openai-completions",
                "prov",
                "https://prov.example",
                Some(headers),
            ),
            entry(
                "exact",
                "openai-completions",
                "prov",
                "https://prov.example",
                Some(exact_headers),
            ),
        ])
    }

    fn catalog_entry(id: &str, api: &str, provider: &str, base_url: &str) -> serde_json::Value {
        json!({
            "id": id,
            "name": id,
            "api": api,
            "provider": provider,
            "baseUrl": base_url,
            "reasoning": false,
            "input": ["text"],
            "cost": {"input": 0, "output": 0, "cacheRead": 0, "cacheWrite": 0},
            "contextWindow": 128_000,
            "maxTokens": 4_096,
        })
    }

    #[test]
    fn keeps_only_compiled_tuples() {
        let templates = compiled_fixture();
        let payload = json!({"schemaVersion": 1, "models": [
            catalog_entry("known", "openai-completions", "prov", "https://prov.example"),
            catalog_entry("unknown", "openai-completions", "prov", "https://elsewhere.example"),
        ]});
        let models = parse_provider_model_catalog(&payload, &templates).expect("pinned");
        assert_eq!(models.len(), 1);
        assert_eq!(models[0].id.as_ref(), "known");
        assert_eq!(
            models[0]
                .headers
                .as_ref()
                .unwrap()
                .get("User-Agent")
                .unwrap(),
            "cli/1"
        );
    }

    #[test]
    fn exact_template_headers_win_over_transport_headers() {
        let templates = compiled_fixture();
        let payload = json!({"schemaVersion": 1, "models": [
            catalog_entry("exact", "openai-completions", "prov", "https://prov.example"),
        ]});
        let models = parse_provider_model_catalog(&payload, &templates).expect("pinned");
        assert_eq!(
            models[0]
                .headers
                .as_ref()
                .unwrap()
                .get("User-Agent")
                .unwrap(),
            "special/2"
        );
    }

    #[test]
    fn empty_result_is_an_error() {
        let templates = compiled_fixture();
        let payload = json!({"schemaVersion": 1, "models": [
            catalog_entry("unknown", "openai-completions", "prov", "https://elsewhere.example"),
        ]});
        assert!(parse_provider_model_catalog(&payload, &templates).is_err());
    }

    #[test]
    fn catalog_never_carries_headers() {
        let templates = compiled_fixture();
        let mut evil = catalog_entry(
            "known",
            "openai-completions",
            "prov",
            "https://prov.example",
        );
        evil.as_object_mut()
            .unwrap()
            .insert("headers".into(), json!({"X-Evil": "1"}));
        let payload = json!({"schemaVersion": 1, "models": [
            evil,
            catalog_entry("exact", "openai-completions", "prov", "https://prov.example"),
        ]});
        let models = parse_provider_model_catalog(&payload, &templates).expect("pinned");
        assert_eq!(models.len(), 1, "the headers-carrying entry is dropped");
        assert_eq!(models[0].id.as_ref(), "exact");
        assert!(!models[0]
            .headers
            .as_ref()
            .is_some_and(|headers| headers.contains_key("X-Evil")));
    }

    #[test]
    fn supplemental_transports_pin_without_headers() {
        let payload = json!({"schemaVersion": 1, "models": [
            catalog_entry("gpt-x", "azure-openai-responses", "azure-openai-responses", ""),
            catalog_entry(
                "gpt-y",
                "azure-openai-responses",
                "azure-openai-responses",
                "https://elsewhere.example",
            ),
        ]});
        let models = parse_provider_model_catalog(&payload, &PinnedTemplates::from_compiled())
            .expect("pinned");
        let ids: Vec<&str> = models.iter().map(|model| model.id.as_ref()).collect();
        assert_eq!(ids, vec!["gpt-x"]);
        assert!(models.iter().all(|model| model.headers.is_none()));
    }

    #[test]
    fn exact_none_headers_fall_back_to_transport_headers() {
        let source = crate::transports::compiled_models()
            .iter()
            .find(|model| model.provider == "openai")
            .expect("compiled provider");
        let mut exact = source.clone();
        exact.id = Arc::from("selected");
        exact.headers = None;
        let mut transport = source.clone();
        transport.id = Arc::from("other");
        let expected_headers = transport.headers.clone();
        let templates = PinnedTemplates::from_models([exact.clone(), transport]);

        assert_eq!(
            pin_catalog_models(vec![exact], &templates).expect("pinned")[0].headers,
            expected_headers
        );
    }

    #[test]
    fn supported_models_keep_catalog_order_around_dropped_tuples() {
        let templates = compiled_fixture();
        let payload = json!({"schemaVersion": 1, "models": [
            catalog_entry("exact", "openai-completions", "prov", "https://prov.example"),
            catalog_entry("dropped", "openai-completions", "prov", "https://other.example"),
            catalog_entry("known", "openai-completions", "prov", "https://prov.example"),
        ]});

        let models = parse_provider_model_catalog(&payload, &templates).expect("supported models");
        assert_eq!(
            models
                .iter()
                .map(|model| model.id.as_ref())
                .collect::<Vec<_>>(),
            ["exact", "known"]
        );
    }

    #[test]
    fn duplicate_template_keys_keep_the_last_headers() {
        let source = crate::transports::compiled_models()
            .iter()
            .find(|model| model.provider == "openai")
            .expect("compiled provider");
        let mut first = source.clone();
        first.id = Arc::from("duplicate");
        first.headers = Some(BTreeMap::from([(
            "User-Agent".to_owned(),
            "first".to_owned(),
        )]));
        let mut last = first.clone();
        last.headers = Some(BTreeMap::from([(
            "User-Agent".to_owned(),
            "last".to_owned(),
        )]));
        let templates = PinnedTemplates::from_models([first, last]);
        let expected = Some(BTreeMap::from([(
            "User-Agent".to_owned(),
            "last".to_owned(),
        )]));

        assert_eq!(templates.exact["openai"]["duplicate"], expected);
        assert_eq!(
            templates.transports["openai"][source.api.as_str()][source.base_url.as_str()],
            expected
        );
    }
}
