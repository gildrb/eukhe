use eukhe_types::budget::{LimitValue, RunLimits};

use super::{run_prefix, RunAsk};

/// A message's `/b` prefix names presets and limits; a message without
/// one has none, and a value that does not read is refused by name.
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
