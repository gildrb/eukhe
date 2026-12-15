//! Catalog-reported model metrics (`int`, `tps`).
//!
//! The table is keyed by exact `(provider, id)` identity: a metric belongs
//! only to the catalog entry it was reported for. Models outside the table
//! keep both metrics absent rather than inheriting a value from another
//! provider.

use std::collections::HashMap;
use std::fmt;
use std::sync::LazyLock;

use eukhe_types::JsNumber;

use crate::Model;

const TABLE: &str = include_str!("../catalog/model-metrics.tsv");

/// One row of the metrics table; an empty cell stays absent.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
struct CatalogMetrics {
    int: Option<JsNumber>,
    tps: Option<JsNumber>,
}

#[derive(Debug, PartialEq, Eq)]
enum TableDefect {
    MissingHeader,
    UnexpectedHeader {
        found: &'static str,
    },
    Columns {
        line: usize,
        found: usize,
    },
    EmptyKey {
        line: usize,
    },
    InvalidMetric {
        line: usize,
        field: &'static str,
        raw: &'static str,
    },
    DuplicateKey {
        line: usize,
        provider: &'static str,
        id: &'static str,
    },
}

impl fmt::Display for TableDefect {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MissingHeader => write!(f, "missing header"),
            Self::UnexpectedHeader { found } => write!(f, "unexpected header {found:?}"),
            Self::Columns { line, found } => {
                write!(f, "line {line}: expected 4 columns, found {found}")
            }
            Self::EmptyKey { line } => write!(f, "line {line}: empty provider or id"),
            Self::InvalidMetric { line, field, raw } => {
                write!(f, "line {line}: invalid {field} value {raw:?}")
            }
            Self::DuplicateKey { line, provider, id } => {
                write!(f, "line {line}: duplicate key {provider}/{id}")
            }
        }
    }
}

fn parse_metric(
    raw: &'static str,
    line: usize,
    field: &'static str,
) -> Result<Option<JsNumber>, TableDefect> {
    if raw.is_empty() {
        return Ok(None);
    }
    let value = raw
        .parse::<f64>()
        .map_err(|_| TableDefect::InvalidMetric { line, field, raw })?;
    if !value.is_finite() || value < 0.0 {
        return Err(TableDefect::InvalidMetric { line, field, raw });
    }
    Ok(Some(JsNumber(value)))
}

fn parse_metrics(
    table: &'static str,
) -> Result<HashMap<(&'static str, &'static str), CatalogMetrics>, TableDefect> {
    let mut lines = table.lines();
    match lines.next() {
        Some("provider\tid\tint\ttps") => {}
        Some(found) => return Err(TableDefect::UnexpectedHeader { found }),
        None => return Err(TableDefect::MissingHeader),
    }
    let mut metrics = HashMap::new();
    for (offset, line) in lines.enumerate() {
        let line_number = offset + 2;
        let columns: Vec<&'static str> = line.split('\t').collect();
        let [provider, id, raw_int, raw_tps] = columns.as_slice() else {
            return Err(TableDefect::Columns {
                line: line_number,
                found: columns.len(),
            });
        };
        let (provider, id, raw_int, raw_tps) = (*provider, *id, *raw_int, *raw_tps);
        if provider.is_empty() || id.is_empty() {
            return Err(TableDefect::EmptyKey { line: line_number });
        }
        let int = parse_metric(raw_int, line_number, "int")?;
        let tps = parse_metric(raw_tps, line_number, "tps")?;
        if metrics
            .insert((provider, id), CatalogMetrics { int, tps })
            .is_some()
        {
            return Err(TableDefect::DuplicateKey {
                line: line_number,
                provider,
                id,
            });
        }
    }
    Ok(metrics)
}

static METRICS: LazyLock<HashMap<(&'static str, &'static str), CatalogMetrics>> =
    LazyLock::new(|| {
        parse_metrics(TABLE)
            .unwrap_or_else(|defect| panic!("the embedded model metrics table parses: {defect}"))
    });

/// Set `model`'s metrics from its exact `(provider, id)` table row; a
/// model outside the table has both metrics cleared to absent.
pub(crate) fn attach(model: &mut Model) {
    let metrics = METRICS.get(&(model.provider.as_str(), model.id.as_ref()));
    model.int = metrics.and_then(|metrics| metrics.int);
    model.tps = metrics.and_then(|metrics| metrics.tps);
}

/// Attach metrics to every model in a catalog slice.
pub(crate) fn attach_all(models: &mut [Model]) {
    for model in models {
        attach(model);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_embedded_table_parses_every_row() {
        let metrics = parse_metrics(TABLE).expect("embedded table is valid");
        assert_eq!(metrics.len(), 468);
        assert_eq!(
            metrics.values().filter(|row| row.int.is_some()).count(),
            240
        );
        assert_eq!(
            metrics.values().filter(|row| row.tps.is_some()).count(),
            465
        );
        assert_eq!(
            metrics.get(&("anthropic", "claude-haiku-5-5")),
            Some(&CatalogMetrics {
                int: Some(JsNumber(36.5)),
                tps: Some(JsNumber(254.2)),
            })
        );
        assert_eq!(
            metrics.get(&("amazon-bedrock", "deepseek.v3.2")),
            Some(&CatalogMetrics {
                int: None,
                tps: Some(JsNumber(37.1)),
            })
        );
    }

    #[test]
    fn malformed_rows_are_rejected() {
        assert_eq!(
            parse_metrics("provider\tid\tint\ttps\np\tm\t1\n"),
            Err(TableDefect::Columns { line: 2, found: 3 })
        );
        assert_eq!(
            parse_metrics("provider\tid\tint\ttps\np\tm\t-1\t2\n"),
            Err(TableDefect::InvalidMetric {
                line: 2,
                field: "int",
                raw: "-1",
            })
        );
        assert_eq!(
            parse_metrics("provider\tid\tint\ttps\np\tm\t1\tNaN\n"),
            Err(TableDefect::InvalidMetric {
                line: 2,
                field: "tps",
                raw: "NaN",
            })
        );
        assert_eq!(
            parse_metrics("provider\tid\tint\ttps\np\tm\t1\t2\np\tm\t3\t4\n"),
            Err(TableDefect::DuplicateKey {
                line: 3,
                provider: "p",
                id: "m",
            })
        );
    }

    fn model(provider: &str, id: &str) -> Model {
        serde_json::from_value(serde_json::json!({
            "id": id, "name": id, "api": "openai-completions", "provider": provider,
            "baseUrl": "https://example.invalid/v1", "reasoning": false, "input": ["text"],
            "cost": { "input": 0, "output": 0, "cacheRead": 0, "cacheWrite": 0 },
            "contextWindow": 128_000, "maxTokens": 4_096
        }))
        .expect("a model deserializes")
    }

    #[test]
    fn attach_matches_the_exact_provider_and_id() {
        let mut same_id_other_provider = model("other", "claude-haiku-5-5");
        same_id_other_provider.int = Some(JsNumber(1.0));
        same_id_other_provider.tps = Some(JsNumber(2.0));
        let mut models = vec![
            model("anthropic", "claude-haiku-5-5"),
            same_id_other_provider,
            model("amazon-bedrock", "deepseek.v3.2"),
        ];
        attach_all(&mut models);
        assert_eq!(
            (models[0].int, models[0].tps),
            (Some(JsNumber(36.5)), Some(JsNumber(254.2)))
        );
        assert_eq!((models[1].int, models[1].tps), (None, None));
        assert_eq!((models[2].int, models[2].tps), (None, Some(JsNumber(37.1))));
    }
}
