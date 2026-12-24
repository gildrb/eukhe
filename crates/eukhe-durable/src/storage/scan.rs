use eukhe_bend::rules::scan;
use eukhe_bend::{expect_core, Entry};
use eukhe_chord::json::{JsonNumber, JsonObject, JsonValue};

use crate::errors::StorageError;
use crate::types::{Cursor, ScanOrder};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ScanStart {
  pub(crate) order: ScanOrder,
  pub(crate) after: Option<i64>,
}

pub(crate) fn scan_start(
  requested: Option<ScanOrder>,
  cursor: Option<&Cursor>,
  fallback: ScanOrder,
) -> Result<ScanStart, StorageError> {
  let (read, after) = cursor_after(cursor);
  let read = cursor.zip(read).map(|(cursor, after)| scan::Cursor {
    after,
    mark: match cursor.get("order") {
      None => scan::Mark::Absent,
      Some(JsonValue::String(order)) if &**order == "ascending" => scan::Mark::Ascending,
      Some(JsonValue::String(order)) if &**order == "descending" => scan::Mark::Descending,
      Some(_) => scan::Mark::Other,
    },
  });
  match expect_core(
    Entry::Scan,
    scan::start(requested.map(order_of), read, order_of(fallback)),
  ) {
    scan::Start::Begin { order, after: from } => Ok(ScanStart {
      order: match order {
        scan::Order::Ascending => ScanOrder::Ascending,
        scan::Order::Descending => ScanOrder::Descending,
      },
      after: if from { after } else { None },
    }),
    scan::Start::Refused(text) => Err(StorageError::request(text)),
  }
}

pub(super) fn cursor_after(cursor: Option<&Cursor>) -> (Option<scan::After>, Option<i64>) {
  let field = cursor.and_then(|cursor| cursor.get("after"));
  let after = safe_integer(field);
  let read = cursor.map(|_| match (field, after) {
    (None, _) => scan::After::Absent,
    (Some(_), None) => scan::After::NotSafe,
    (Some(_), Some(_)) => scan::After::Safe,
  });
  (read, after)
}

pub(super) fn safe_integer(value: Option<&JsonValue>) -> Option<i64> {
  let number = value?.as_f64()?;
  if number.fract() != 0.0 || number.abs() > eukhe_chord::json::MAX_SAFE_INTEGER {
    return None;
  }
  #[expect(
    clippy::cast_possible_truncation,
    reason = "a safe integer fits i64 exactly"
  )]
  Some(number as i64)
}

fn order_of(order: ScanOrder) -> scan::Order {
  match order {
    ScanOrder::Ascending => scan::Order::Ascending,
    ScanOrder::Descending => scan::Order::Descending,
  }
}

pub(crate) fn next_cursor(id: u64, order: ScanOrder) -> Cursor {
  let mut state = JsonObject::new();
  #[expect(clippy::cast_precision_loss, reason = "IDs are safe integers")]
  let after = JsonNumber::new(id as f64).map_or(JsonValue::Null, JsonValue::Number);
  state.insert("after", after);
  state.insert("order", JsonValue::from(order.as_str()));
  Cursor::new(state)
}
