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
  let Ok(value) = raw.parse::<f64>() else {
    return Err(::core::convert::Into::into(TableDefect::InvalidMetric {
      line,
      field,
      raw,
    }));
  };
  if !value.is_finite() || value < 0.0 {
    return Err(TableDefect::InvalidMetric { line, field, raw });
  }
  Ok(Some(JsNumber(value)))
}

fn parse_metrics(
  table: &'static str,
) -> Result<HashMap<(&'static str, &'static str), CatalogMetrics>, TableDefect> {
  let mut lines = table.lines();
  let header = lines.next();
  if header != Some("provider\tid\tint\ttps") {
    return Err(header.map_or(TableDefect::MissingHeader, |found| {
      TableDefect::UnexpectedHeader { found }
    }));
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
#[path = "metrics_tests.rs"]
mod tests;
