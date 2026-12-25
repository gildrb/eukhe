use super::*;
use crate::theme::{ColorMode, Theme};

fn theme() -> Theme {
  Theme::builtin("forge", ColorMode::TrueColor)
}

fn text_of(line: &Line) -> String {
  line.iter().map(|span| span.content.as_str()).collect()
}

/// Chunks merge into the open line the TS way: the first line of a
/// chunk continues the last accumulated line, later chunk lines open
/// their own rows, and carriage returns normalize to newlines.
#[test]
fn chunks_merge_into_the_open_line() {
  let mut card = BashExecutionCard::new_running("u-1", "echo x", false);
  card.append_output("hel");
  card.append_output("lo\nwor");
  card.append_output("ld\r\n!");
  assert_eq!(card.output, "hello\nworld\n!");
}

/// The collapsed preview keeps the LAST twenty visual lines and the
/// `... N more lines` row names the logical tail (TS counts hidden
/// LOGICAL lines while `truncateToVisualLines` hides visual ones).
#[test]
fn collapsed_preview_keeps_the_last_twenty_visual_lines() {
  let mut card = BashExecutionCard::new_running("u-1", "seq", false);
  for line in 1..=40 {
    card.append_output(&format!("line-{line}\n"));
  }
  card.set_complete(Some(0), false, None, None);
  let rows = render_bash_execution(&card, 0, false, "esc", &theme(), 80);
  let flat: Vec<String> = rows.iter().map(text_of).collect();
  assert_eq!(
    flat.first().map(String::as_str),
    Some("-".repeat(80).as_str())
  );
  assert!(flat.contains(&" $ seq".to_string()), "header: {flat:?}");
  assert!(flat.contains(&" line-40".to_string()), "tail: {flat:?}");
  assert!(
    !flat.iter().any(|row| row.contains("line-20")),
    "the older half is hidden: {flat:?}"
  );
  assert!(
    flat.iter().any(|row| row.contains("more lines")),
    "the hidden count names the cut: {flat:?}"
  );
  assert_eq!(
    flat.last().map(String::as_str),
    Some("-".repeat(80).as_str())
  );
}

/// The settled run marks itself with `(exit N)` for a non-zero exit,
/// `(cancelled)` for a cancellation, and the truncation notice only
/// when a spill file exists (TS `statusParts` ordering).
#[test]
fn settled_status_markers_match_the_ts_shape() {
  let mut card = BashExecutionCard::new_running("u-1", "false", false);
  card.set_complete(Some(1), false, None, None);
  let rows = render_bash_execution(&card, 0, false, "esc", &theme(), 80);
  let flat: Vec<String> = rows.iter().map(text_of).collect();
  assert!(flat.contains(&" (exit 1)".to_string()), "{flat:?}");
  assert!(
    !flat.iter().any(|row| row.contains("Output bounded")),
    "no path, no notice: {flat:?}"
  );

  let mut card = BashExecutionCard::new_running("u-1", "sleep", false);
  card.set_complete(None, true, None, None);
  let rows = render_bash_execution(&card, 0, false, "esc", &theme(), 80);
  let flat: Vec<String> = rows.iter().map(text_of).collect();
  assert!(flat.contains(&" (cancelled)".to_string()), "{flat:?}");

  let mut card = BashExecutionCard::new_running("u-1", "big", false);
  card.set_failed("spawn failed");
  let rows = render_bash_execution(&card, 0, false, "esc", &theme(), 80);
  let flat: Vec<String> = rows.iter().map(text_of).collect();
  assert!(
    flat.contains(&" (failed: spawn failed)".to_string()),
    "{flat:?}"
  );
}

/// The `!!` variant renders the borders and header through the dim
/// color (TS `excludeFromContext` picks the color key), and a running
/// card owns the loader row with its cancel hint.
#[test]
fn excluded_runs_render_dim_and_the_loader_names_the_cancel_key() {
  let card = BashExecutionCard::new_running("u-1", "secret", true);
  let rows = render_bash_execution(&card, 3, false, "esc", &theme(), 80);
  let flat: Vec<String> = rows.iter().map(text_of).collect();
  assert!(flat.contains(&" $ secret".to_string()), "{flat:?}");
  assert!(
    flat
      .iter()
      .any(|row| row.contains("Running... (esc to cancel)")),
    "loader: {flat:?}"
  );
  let dim = theme().fg_style(ThemeColor::Dim);
  assert!(rows[0][0].style == dim, "the border is dim for !!");
}

/// The expanded card shows the full context-truncated output (no
/// `... N more lines` row).
#[test]
fn expanded_card_shows_everything() {
  let mut card = BashExecutionCard::new_running("u-1", "seq", false);
  for line in 1..=30 {
    card.append_output(&format!("line-{line}\n"));
  }
  card.set_complete(Some(0), false, None, None);
  let rows = render_bash_execution(&card, 0, true, "esc", &theme(), 80);
  let flat: Vec<String> = rows.iter().map(text_of).collect();
  assert!(flat.contains(&" line-1".to_string()), "{flat:?}");
  assert!(
    !flat.iter().any(|row| row.contains("more lines")),
    "expanded hides nothing: {flat:?}"
  );
}

/// A long stream retains only the budget suffix `truncate_tail`
/// needs (bounded memory), while the rendered rows stay
/// byte-identical to the untrimmed stream's: the retained buffer is
/// a suffix that already exceeds `TAIL_MAX_BYTES`, so the tail window
/// and its truncation flag are the same.
#[test]
fn long_streams_retain_a_budget_suffix_and_render_unchanged() {
  let mut card = BashExecutionCard::settled("big", false);
  card.set_complete(Some(0), false, None, Some("/tmp/spill.txt".to_string()));
  let mut full = String::new();
  let phases: [Vec<String>; 3] = [
    (0..6000).map(|n| format!("é line {n}\n")).collect(),
    std::iter::repeat_n("日本".repeat(1000), 20).collect(),
    vec!["\nlast".to_string()],
  ];
  for phase in phases {
    for chunk in phase {
      full.push_str(&chunk);
      card.append_output(&chunk);
      // +3: the trim backs up to a char boundary.
      assert!(
        card.output.len() <= crate::bash_bang::TAIL_MAX_BYTES + 4,
        "the card keeps only the budget suffix: {}",
        card.output.len()
      );
    }
    for expanded in [false, true] {
      let reference = BashExecutionCard {
        output: full.clone(),
        ..card.clone()
      };
      assert_eq!(
        render_bash_execution(&card, 0, expanded, "esc", &theme(), 120),
        render_bash_execution(&reference, 0, expanded, "esc", &theme(), 120),
        "the trimmed suffix renders the same rows (expanded={expanded})"
      );
    }
  }
}
