use std::fmt;

use eukhe_ai::utils::json_parse::{
  json_parse, parse_json_with_repair, PARSE_ERROR_KEY, RAW_JSON_KEY,
};
use eukhe_bend::rules::arg_repair::{
  self, Arg, Container, Prop, Reading, Record, Refusal, Verdict,
};
use eukhe_bend::wire::WireError;
use eukhe_types::pi_ai::{JsonObject as PiJsonObject, JsonValue as PiJsonValue, ToolSchema};
use serde::{Deserialize, Serialize};

use crate::harness::types::{ToolDiagnostic, ToolDiagnosticSeverity};

pub const ARGUMENT_REPAIRED: &str = "argument_repaired";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArgAlias {
  pub alias: &'static str,
  pub canonical: &'static str,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RefusedArg {
  pub key: &'static str,
  pub hint: &'static str,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ArgDialect {
  pub aliases: Vec<ArgAlias>,
  pub refused: Vec<RefusedArg>,
}

impl ArgDialect {
  #[must_use]
  pub fn alias(mut self, canonical: &'static str, aliases: &[&'static str]) -> Self {
    self
      .aliases
      .extend(aliases.iter().map(|&alias| ArgAlias { alias, canonical }));
    self
  }

  #[must_use]
  pub fn refuse(mut self, keys: &[&'static str], hint: &'static str) -> Self {
    self
      .refused
      .extend(keys.iter().map(|&key| RefusedArg { key, hint }));
    self
  }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Repair {
  Alias {
    from: String,
    to: String,
  },
  Coercion {
    key: String,
    from: PiJsonValue,
    to: PiJsonValue,
  },
}

impl fmt::Display for Repair {
  fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::Alias { from, to } => write!(formatter, "Repaired argument: {from} read as {to}"),
      Self::Coercion { key, from, to } => {
        write!(formatter, "Repaired argument: {key}={from} read as {to}")
      }
    }
  }
}

impl Repair {
  #[must_use]
  pub fn diagnostic(&self) -> ToolDiagnostic {
    ToolDiagnostic {
      severity: ToolDiagnosticSeverity::Warn,
      code: Some(ARGUMENT_REPAIRED.to_owned()),
      message: self.to_string(),
      omitted: None,
      artifact: None,
      lines: None,
    }
  }
}

impl From<Record> for Repair {
  fn from(record: Record) -> Self {
    match record {
      Record::Alias { from, to } => Self::Alias { from, to },
      Record::Coercion { key, from, to } => Self::Coercion { key, from, to },
    }
  }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Repaired {
  pub arguments: PiJsonObject,
  pub repairs: Vec<Repair>,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ArgumentError {
  #[error("{tool} got arguments that are not valid JSON. Send one JSON object.\nParse error: {error}\nRaw JSON:\n{raw}")]
  NotJson {
    tool: String,
    error: String,
    raw: String,
  },
  #[error("{tool} got arguments too large to read: {error}")]
  TooLarge { tool: String, error: WireError },
  #[error("{tool} does not take `{key}`: {hint}")]
  Refused {
    tool: String,
    key: String,
    hint: String,
  },
  #[error("{tool} has no argument `{key}`. Valid arguments: {}.", valid.join(", "))]
  Unknown {
    tool: String,
    key: String,
    valid: Vec<String>,
  },
  #[error("{tool} got `{canonical}` twice (as {}); send it once as `{canonical}`.", keys.join(" and "))]
  Ambiguous {
    tool: String,
    canonical: String,
    keys: Vec<String>,
  },
}

const MAX_KEY_DECODE_DEPTH: usize = 3;

fn plain_key(key: &str) -> Option<String> {
  let mut plain: Option<String> = None;
  for _ in 0..MAX_KEY_DECODE_DEPTH {
    let current = plain.as_deref().unwrap_or(key);
    if current.len() < 2 || !current.starts_with('"') || !current.ends_with('"') {
      break;
    }
    let Ok(PiJsonValue::String(inner)) = json_parse(current) else {
      break;
    };
    plain = Some(inner);
  }
  plain
}

fn reading(value: &PiJsonValue) -> Reading {
  let PiJsonValue::String(text) = value else {
    return Reading::default();
  };
  let trimmed = text.trim();
  let container = if trimmed.starts_with('{') {
    Container::Brace(match parse_json_with_repair(trimmed) {
      Ok(PiJsonValue::Object(object)) => Some(object),
      Ok(_) | Err(_) => None,
    })
  } else if trimmed.starts_with('[') {
    Container::Bracket(match parse_json_with_repair(trimmed) {
      Ok(PiJsonValue::Array(array)) => Some(array),
      Ok(_) | Err(_) => None,
    })
  } else {
    Container::Plain
  };
  Reading {
    number: trimmed
      .parse::<f64>()
      .ok()
      .and_then(serde_json::Number::from_f64)
      .map(PiJsonValue::Number),
    container,
  }
}

/// # Errors
pub fn repair_arguments(
  tool: &str,
  parameters: &ToolSchema,
  dialect: &ArgDialect,
  raw: PiJsonObject,
) -> Result<Repaired, ArgumentError> {
  if let Some(PiJsonValue::String(error)) = raw.get(PARSE_ERROR_KEY) {
    let text = raw.get(RAW_JSON_KEY).and_then(PiJsonValue::as_str);
    return Err(ArgumentError::NotJson {
      tool: tool.to_owned(),
      error: error.clone(),
      raw: text.unwrap_or_default().to_owned(),
    });
  }
  let schema = parameters.json();
  let none = PiJsonObject::new();
  let properties = schema
    .get("properties")
    .and_then(PiJsonValue::as_object)
    .unwrap_or(&none);
  let args = raw
    .into_iter()
    .map(|(key, value)| Arg {
      plain: plain_key(&key),
      reading: reading(&value),
      key,
      value,
    })
    .collect();
  let verdict = arg_repair::repair(
    arg_repair::Schema {
      props: properties.iter().map(|(name, declared)| Prop {
        name,
        kind: declared.get("type").and_then(PiJsonValue::as_str),
        items: declared
          .get("items")
          .and_then(|items| items.get("type"))
          .and_then(PiJsonValue::as_str),
      }),
      closed: schema.get("additionalProperties") == Some(&PiJsonValue::Bool(false)),
    },
    arg_repair::Dialect {
      aliases: dialect
        .aliases
        .iter()
        .map(|alias| (alias.alias, alias.canonical)),
      refused: dialect
        .refused
        .iter()
        .map(|refused| (refused.key, refused.hint)),
    },
    args,
  )
  .map_err(|error| ArgumentError::TooLarge {
    tool: tool.to_owned(),
    error,
  })?;
  let tool = tool.to_owned();
  match verdict {
    Verdict::Repaired { arguments, records } => Ok(Repaired {
      arguments,
      repairs: records.into_iter().map(Repair::from).collect(),
    }),
    Verdict::Rejected(Refusal::Refused { key, hint }) => {
      Err(ArgumentError::Refused { tool, key, hint })
    }
    Verdict::Rejected(Refusal::Unknown { key, valid }) => {
      Err(ArgumentError::Unknown { tool, key, valid })
    }
    Verdict::Rejected(Refusal::Ambiguous {
      canonical,
      first,
      key,
    }) => Err(ArgumentError::Ambiguous {
      tool,
      canonical,
      keys: vec![format!("`{first}`"), format!("`{key}`")],
    }),
  }
}

#[cfg(test)]
#[path = "arguments_tests.rs"]
mod tests;
