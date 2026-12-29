use crate::budget::{BudgetDimension, BudgetLimits, LimitValue, RunLimits, BUDGET_AMOUNT_MAX};

const KEYS: &str = "cost=<dollars>, tokens=<n>, time=<duration>, calls=<n>, requests=<n>";

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum BudgetTextError {
  #[error("{name} \"{value}\": expected {expected}")]
  Malformed {
    name: String,
    value: String,
    expected: &'static str,
  },
  #[error("{name} \"{value}\": a budget amount is more than zero")]
  Zero { name: String, value: String },
  #[error("{name} \"{value}\": a budget holds at most {max}")]
  TooLarge {
    name: String,
    value: String,
    max: String,
  },
  #[error("\"{word}\": expected one of {KEYS}")]
  UnknownWord { word: String },
  #[error("{name} is given twice")]
  Repeated { name: String },
  #[error("name at least one of {KEYS}")]
  NoAmount,
}

fn scaled(number: &str, scale: u64) -> Option<u128> {
  let (whole, fraction) = match number.split_once('.') {
    Some((whole, fraction)) if !fraction.is_empty() => (whole, fraction),
    Some(_) => return None,
    None => (number, ""),
  };
  let digits = |text: &str| text.bytes().all(|byte| byte.is_ascii_digit());
  if whole.is_empty() || !digits(whole) || !digits(fraction) {
    return None;
  }
  let value = |text: &str| {
    text.bytes().fold(0_u128, |sum, byte| {
      sum
        .saturating_mul(10)
        .saturating_add(u128::from(byte - b'0'))
    })
  };
  let (kept, rest) = fraction.split_at(fraction.len().min(12));
  let numerator = value(kept) * u128::from(scale);
  let denominator = 10_u128.pow(u32::try_from(kept.len()).unwrap_or(0));
  let rounds_up = numerator % denominator != 0 || rest.bytes().any(|byte| byte != b'0');
  Some(
    value(whole)
      .saturating_mul(u128::from(scale))
      .saturating_add(numerator / denominator)
      .saturating_add(u128::from(rounds_up)),
  )
}

fn strip_unit(text: &str, suffix: char) -> Option<&str> {
  let last = text.chars().next_back()?;
  last
    .eq_ignore_ascii_case(&suffix)
    .then(|| &text[..text.len() - last.len_utf8()])
}

fn whole(text: &str) -> Option<u128> {
  if text.contains('.') {
    None
  } else {
    scaled(text, 1)
  }
}

/// # Errors
pub fn parse_amount(
  dimension: BudgetDimension,
  name: &str,
  text: &str,
) -> Result<u64, BudgetTextError> {
  let text = text.trim();
  let (amount, expected) = match dimension {
    BudgetDimension::Cost => (
      scaled(text.strip_prefix('$').unwrap_or(text), 1_000_000),
      "dollars, like 1.50 or $1.50",
    ),
    BudgetDimension::Tokens => (
      if let Some(thousands) = strip_unit(text, 'k') {
        scaled(thousands, 1_000)
      } else if let Some(millions) = strip_unit(text, 'm') {
        scaled(millions, 1_000_000)
      } else {
        scaled(text, 1)
      },
      "a token count, like 200000, 200k or 1.5m",
    ),
    BudgetDimension::Time => (
      if let Some(seconds) = strip_unit(text, 's') {
        scaled(seconds, 1_000)
      } else if let Some(minutes) = strip_unit(text, 'm') {
        scaled(minutes, 60_000)
      } else if let Some(hours) = strip_unit(text, 'h') {
        scaled(hours, 3_600_000)
      } else {
        None
      },
      "a duration, like 90s, 10m or 2h",
    ),
    BudgetDimension::ToolCalls => (whole(text), "a whole number of tool calls, like 50"),
    BudgetDimension::Requests => (whole(text), "a whole number of model requests, like 30"),
  };
  let stored = amount.map(|amount| {
    u64::try_from(amount)
      .ok()
      .filter(|amount| *amount <= BUDGET_AMOUNT_MAX)
  });
  let value = || text.to_string();
  match stored {
    Some(Some(amount)) if amount > 0 => Ok(amount),
    Some(Some(_)) => Err(BudgetTextError::Zero {
      name: name.to_string(),
      value: value(),
    }),
    Some(None) => Err(BudgetTextError::TooLarge {
      name: name.to_string(),
      value: value(),
      max: match dimension {
        BudgetDimension::Cost => format!(
          "${}.{:06}",
          BUDGET_AMOUNT_MAX / 1_000_000,
          BUDGET_AMOUNT_MAX % 1_000_000
        ),
        BudgetDimension::Tokens => format!("{BUDGET_AMOUNT_MAX} tokens"),
        BudgetDimension::Time => format!("{}h", BUDGET_AMOUNT_MAX / 3_600_000),
        BudgetDimension::ToolCalls => format!("{BUDGET_AMOUNT_MAX} tool calls"),
        BudgetDimension::Requests => format!("{BUDGET_AMOUNT_MAX} requests"),
      },
    }),
    None => Err(BudgetTextError::Malformed {
      name: name.to_string(),
      value: value(),
      expected,
    }),
  }
}

/// # Errors
pub fn parse_limit(
  dimension: BudgetDimension,
  name: &str,
  text: &str,
) -> Result<LimitValue, BudgetTextError> {
  if text.trim() == LimitValue::UNLIMITED {
    return Ok(LimitValue::Unlimited);
  }
  parse_amount(dimension, name, text).map(LimitValue::At)
}

fn assignments(
  text: &str,
  read: impl Fn(BudgetDimension, &str, &str) -> Result<LimitValue, BudgetTextError>,
) -> Result<RunLimits, BudgetTextError> {
  let mut limits = RunLimits::default();
  for word in text.split_whitespace() {
    let unknown = || BudgetTextError::UnknownWord {
      word: word.to_string(),
    };
    let (key, value) = word.split_once('=').ok_or_else(unknown)?;
    let dimension = key_dimension(key).ok_or_else(unknown)?;
    if limits.get(dimension).is_some() {
      return Err(BudgetTextError::Repeated {
        name: key.to_string(),
      });
    }
    limits = limits.with(dimension, Some(read(dimension, key, value)?));
  }
  if limits.is_unset() {
    return Err(BudgetTextError::NoAmount);
  }
  Ok(limits)
}

#[must_use]
pub fn key_dimension(key: &str) -> Option<BudgetDimension> {
  const DIMENSIONS: [(&str, BudgetDimension); 5] = [
    ("cost", BudgetDimension::Cost),
    ("tokens", BudgetDimension::Tokens),
    ("time", BudgetDimension::Time),
    ("calls", BudgetDimension::ToolCalls),
    ("requests", BudgetDimension::Requests),
  ];
  DIMENSIONS
    .iter()
    .find_map(|&(name, dimension)| (key == name).then_some(dimension))
}

/// # Errors
pub fn parse_assignments(text: &str) -> Result<BudgetLimits, BudgetTextError> {
  assignments(text, |dimension, key, value| {
    parse_amount(dimension, key, value).map(LimitValue::At)
  })
  .map(|limits| limits.counted())
}

/// # Errors
pub fn parse_limits(text: &str) -> Result<RunLimits, BudgetTextError> {
  assignments(text, parse_limit)
}

#[cfg(test)]
mod tests;
