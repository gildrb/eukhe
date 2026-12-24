use eukhe_bend::rules::limits::{prefix, Key, Prefix};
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
        Some(dimension) => match parse_limit(dimension, key, value) {
          Ok(_) => BudgetTextError::Repeated {
            name: key.to_owned(),
          },
          Err(error) => error,
        },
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
    let (dimension, name) = match key {
      Key::Cost => (BudgetDimension::Cost, "cost"),
      Key::Tokens => (BudgetDimension::Tokens, "tokens"),
      Key::Time => (BudgetDimension::Time, "time"),
      Key::Calls => (BudgetDimension::ToolCalls, "calls"),
      Key::Requests => (BudgetDimension::Requests, "requests"),
    };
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

impl BudgetGate {
  /// # Errors
  pub fn begin_message(
    &self,
    kind: RunKind,
    joins: bool,
    text: &str,
  ) -> Result<String, MessageError> {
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
      return Ok(text.to_owned());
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
    Ok(ask.rest)
  }
}

#[cfg(test)]
mod tests {
  use eukhe_types::budget::{LimitValue, RunLimits};

  use super::{run_prefix, RunAsk};

  #[test]
  fn the_b_prefix_reads_presets_and_limits() {
    let read =
      |text: &str| run_prefix(text, &["quick", "deep", "mine"]).map_err(|error| error.to_string());
    let ask = |presets: &[&str], set: RunLimits, rest: &str| {
      Ok(Some(RunAsk {
        presets: presets.iter().map(|name| (*name).to_owned()).collect(),
        set,
        rest: rest.to_owned(),
      }))
    };
    assert_eq!(
      [
        read("fix the parser"),
        read("/budget"),
        read("/b quick fix the parser"),
        read("/b mine cost=2 time=unlimited fix it"),
        read("/b cost=abc fix it"),
        read("/b cost=1 cost=2 fix it"),
      ],
      [
        Ok(None),
        Ok(None),
        ask(&["quick"], RunLimits::default(), "fix the parser"),
        ask(
          &["mine"],
          RunLimits {
            cost_micros: Some(LimitValue::At(2_000_000)),
            time_ms: Some(LimitValue::Unlimited),
            ..RunLimits::default()
          },
          "fix it"
        ),
        Err("cost \"abc\": expected dollars, like 1.50 or $1.50".to_string()),
        Err("cost is given twice".to_string()),
      ]
    );
  }
}
