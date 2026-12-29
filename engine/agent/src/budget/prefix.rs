use eukhe_bend::rules::limits::{prefix, Prefix};
use eukhe_types::budget::{BudgetDimension, RunKind, RunLimits};
use eukhe_types::budget_input::{key_dimension, parse_limit, BudgetTextError};

use super::runs::{RunError, RunStart};
use super::BudgetGate;

const SHIPPED_PRESETS: [&str; 2] = ["quick", "deep"];

#[derive(Debug, Clone, PartialEq, Eq)]
struct RunAsk {
  presets: Vec<String>,
  set: RunLimits,
  rest: String,
}

#[derive(Debug, thiserror::Error)]
pub enum MessageError {
  #[error(transparent)]
  Prefix(#[from] BudgetTextError),
  #[error(transparent)]
  Run(#[from] RunError),
}

fn run_prefix(message: &str, names: &[&str]) -> Result<Option<RunAsk>, BudgetTextError> {
  if !message.starts_with(['/', '\u{ff0f}']) {
    return Ok(None);
  }
  let (presets, pairs, rest) = match prefix(message, names) {
    Ok(Prefix::Read {
      presets,
      pairs,
      rest,
    }) => (presets, pairs, rest),
    Ok(Prefix::Refused { word }) => {
      let (key, value) = word.split_once('=').unwrap_or((&word, ""));
      return Err(match key_dimension(key) {
        Some(_) if !value.is_empty() => BudgetTextError::Repeated {
          name: key.to_owned(),
        },
        Some(dimension) => {
          if let Err(error) = parse_limit(dimension, key, value) {
            error
          } else {
            BudgetTextError::Repeated {
              name: key.to_owned(),
            }
          }
        }
        None => BudgetTextError::UnknownWord { word },
      });
    }
    Err(_) => return Ok(None),
  };
  if presets.is_empty() && pairs.is_empty() && rest == message {
    return Ok(None);
  }
  let mut set = RunLimits::default();
  for (key, value) in pairs {
    let (dimension, name) = KEY_FACTS[key as usize];
    set = set.with(dimension, Some(parse_limit(dimension, name, &value)?));
  }
  Ok(Some(RunAsk {
    presets: presets
      .into_iter()
      .filter_map(|place| names.get(place).map(|name| (*name).to_owned()))
      .collect(),
    set,
    rest,
  }))
}

const KEY_FACTS: [(BudgetDimension, &str); 5] = [
  (BudgetDimension::Cost, "cost"),
  (BudgetDimension::Tokens, "tokens"),
  (BudgetDimension::Time, "time"),
  (BudgetDimension::ToolCalls, "calls"),
  (BudgetDimension::Requests, "requests"),
];

impl BudgetGate {
  /// # Errors
  pub(crate) fn begin_message(
    &self,
    kind: RunKind,
    joins: bool,
    text: &str,
  ) -> Result<Option<String>, MessageError> {
    let presets = self.facts().presets;
    let names: Vec<&str> = SHIPPED_PRESETS
      .into_iter()
      .chain(
        presets
          .as_object()
          .into_iter()
          .flat_map(|own| own.keys().map(String::as_str)),
      )
      .collect();
    let Some(ask) = run_prefix(text, &names)? else {
      if !joins {
        self.start_run(RunStart {
          kind,
          ..RunStart::default()
        })?;
      }
      return Ok(None);
    };
    if joins {
      self.set_asked(ask.set, ask.presets)?;
    } else {
      self.start_run(RunStart {
        kind,
        set: ask.set,
        presets: ask.presets,
        standing: None,
      })?;
    }
    Ok(Some(ask.rest))
  }
}

#[cfg(test)]
#[path = "prefix_tests.rs"]
mod tests;
