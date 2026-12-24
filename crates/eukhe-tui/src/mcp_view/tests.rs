use super::*;
use crate::keybindings::KeybindingsManager;
use crate::theme::{ColorMode, Theme};
use serde_json::json;

fn theme() -> Theme {
  Theme::builtin("forge", ColorMode::TrueColor)
}

fn kb() -> KeybindingsManager {
  KeybindingsManager::new()
}

fn frame_text(view: &mut McpView) -> Vec<String> {
  view
    .render(&theme(), 110, &kb())
    .iter()
    .map(|line| {
      line
        .iter()
        .map(|span| span.content.as_str())
        .collect::<String>()
    })
    .map(|row| row.trim_end().to_string())
    .collect()
}

fn catalog_response() -> serde_json::Value {
  json!({
      "connections": [],
      "services": [
          {
              "serviceId": "fixture-echo", "label": "fixture-echo",
              "connectionStatus": "connected", "connectable": false,
              "usesOAuth": false, "source": "user",
              "connectionIds": ["fixture-echo"], "pasteToken": false,
              "aliases": null
          },
          {
              "serviceId": "notion", "label": "Notion",
              "connectionStatus": "connected", "connectable": false,
              "usesOAuth": true, "source": "catalog",
              "connectionIds": ["notion"], "pasteToken": false,
              "description": "Notion workflows.", "toolCount": 12,
              "verifiedAt": 1_790_000_000
          },
          {
              "serviceId": "linear", "label": "Linear",
              "connectionStatus": "not_connected", "connectable": true,
              "usesOAuth": true, "source": "catalog", "connectionIds": [],
              "aliases": ["linear-app"], "pasteToken": false,
              "description": "Search and update Linear issues.",
              "setupHint": null
          },
          {
              "serviceId": "github", "label": "GitHub",
              "connectionStatus": "setup_required", "connectable": false,
              "usesOAuth": false, "source": "catalog", "connectionIds": [],
              "pasteToken": true, "aliases": [],
              "description": "Inspect repositories.",
              "setupHint": "paste a GitHub personal access token"
          }
      ]
  })
}

#[test]
fn renders_the_ts_inline_panel_shape() {
  let mut view = McpView::from_response(&catalog_response(), 19);
  let rows = frame_text(&mut view);
  let border = "-".repeat(110);
  assert_eq!(rows[0], border, "top rule");
  assert_eq!(rows[1], " >  Search MCP connections", "search field");
  assert_eq!(rows[2], border, "bottom rule");
  let selected = rows
    .iter()
    .find(|row| row.starts_with('>'))
    .expect("selected row");
  assert!(
    selected.starts_with("> fixture-echo"),
    "row primary: {selected}"
  );
  assert!(
    selected.ends_with("Connected"),
    "status flush right: {selected}"
  );
  assert_eq!(rows.len(), 10, "the fixed frame: {rows:?}");
  // The user stdio row's detail falls back to its status (no
  // description); the hint names the accounts step.
  let detail = rows
    .iter()
    .position(|row| row == " Connected")
    .expect("the detail line");
  assert_eq!(
    rows[detail - 1],
    "",
    "one blank row between the rows and the detail line: {rows:?}"
  );
  assert_eq!(
    rows[detail + 1],
    " up/down navigate - Enter manage accounts - Esc close",
    "the hint row"
  );
  // The notion row carries the record's tool count.
  view.handle_key("down", &kb());
  let rows = frame_text(&mut view);
  let selected = rows
    .iter()
    .find(|row| row.starts_with('>'))
    .expect("selected row");
  assert!(
    selected.ends_with("Connected - 12 tools"),
    "the record tool count: {selected}"
  );
  assert!(
    rows.iter().any(|row| row == " Notion workflows."),
    "the description detail line: {rows:?}"
  );
}

#[test]
fn the_frame_height_stays_within_the_viewport_budget() {
  let services: Vec<serde_json::Value> = (0..69)
    .map(|index| {
      json!({
          "serviceId": format!("service-{index}"),
          "label": format!("Service {index}"),
          "connectionStatus": "not_connected", "connectable": true,
          "usesOAuth": true, "source": "catalog",
          "connectionIds": [], "pasteToken": false,
          "description": "A catalog service."
      })
    })
    .collect();
  let data = json!({ "connections": [], "services": services });
  let mut view = McpView::from_response(&data, 19);
  let lines = view.render(&theme(), 110, &kb());
  // search field (3) + window (8) + counter (1) + blank (1) +
  // detail (1) + hint (1).
  assert_eq!(lines.len(), 15, "the dock stays inside its budget");
  assert!(
    lines.iter().any(|line| {
      line
        .iter()
        .map(|span| span.content.as_str())
        .collect::<String>()
        == "  (1/69)"
    }),
    "the scroll counter renders"
  );
  // A short viewport drops the detail line instead of the search
  // field: the frame only shrinks.
  let mut view = McpView::from_response(&data, 7);
  let rows = frame_text(&mut view);
  assert_eq!(rows[0], "-".repeat(110), "the search field stays");
  assert!(
    !rows.iter().any(|row| row.contains("A catalog service.")),
    "the detail line dropped in the short viewport: {rows:?}"
  );
  assert!(rows.len() <= 7, "the short frame stays within budget");
  let mut view = McpView::from_response(&data, 4);
  let rows = frame_text(&mut view);
  assert!(rows.len() <= 4, "the skeleton owns the frame: {rows:?}");
  assert!(
    !rows.iter().any(|row| row.contains("Service 0")),
    "no service row in the too-short frame: {rows:?}"
  );
  assert!(
    !rows.iter().any(|row| row.contains("(1/69)")),
    "no scroll indicator in the too-short frame: {rows:?}"
  );
  // The selected not-connected catalog row's action names the
  // hint (TS `actionText`): no `Enter select` filler.
  assert_eq!(
    rows.last().map(String::as_str),
    Some(" up/down navigate - Enter connect - Esc close"),
    "the hint rides the skeleton's last row"
  );
}

#[test]
fn pasteable_rows_keep_the_honest_status() {
  let mut view = McpView::from_response(&catalog_response(), 19);
  for _ in 0..3 {
    view.handle_key("down", &kb());
  }
  assert_eq!(view.selected_server(), Some("github"));
  let rows = frame_text(&mut view);
  assert!(
    rows.iter().any(|row| row.ends_with("Requires setup")),
    "trailing status: {rows:?}"
  );
  assert!(
    rows
      .iter()
      .any(|row| row == " up/down navigate - Enter paste token - Esc close"),
    "the paste action hint names the step: {rows:?}"
  );
  assert!(
    rows
      .iter()
      .any(|row| row == " paste a GitHub personal access token"),
    "the setup hint detail: {rows:?}"
  );
}

#[test]
fn enter_routes_paste_and_connect() {
  let mut view = McpView::from_response(&catalog_response(), 19);
  assert_eq!(
    view.handle_key("enter", &kb()),
    McpViewAction::Select {
      server: "fixture-echo".to_string(),
      label: "fixture-echo".to_string(),
    }
  );
  view.handle_key("down", &kb());
  assert_eq!(
    view.handle_key("enter", &kb()),
    McpViewAction::Select {
      server: "notion".to_string(),
      label: "Notion".to_string(),
    }
  );
  view.handle_key("down", &kb());
  assert_eq!(
    view.handle_key("enter", &kb()),
    McpViewAction::Select {
      server: "linear".to_string(),
      label: "Linear".to_string(),
    }
  );
  view.handle_key("down", &kb());
  assert_eq!(
    view.handle_key("enter", &kb()),
    McpViewAction::Paste {
      server: "github".to_string(),
      label: "GitHub".to_string(),
    }
  );
}

#[test]
fn navigation_clamps_at_the_list_bounds() {
  let mut view = McpView::from_response(&catalog_response(), 19);
  assert_eq!(
    view.handle_key("up", &kb()),
    McpViewAction::None,
    "up at the first row is inert"
  );
  assert_eq!(view.selected_server(), Some("fixture-echo"));
  for _ in 0..8 {
    view.handle_key("down", &kb());
  }
  assert_eq!(view.selected_server(), Some("github"));
  assert_eq!(
    view.handle_key("down", &kb()),
    McpViewAction::None,
    "down at the last row is inert"
  );
  assert_eq!(view.selected_server(), Some("github"));
}

#[test]
fn escape_cancels() {
  let mut view = McpView::from_response(&catalog_response(), 19);
  assert_eq!(view.handle_key("escape", &kb()), McpViewAction::Cancel);
  assert_eq!(view.handle_key("ctrl+c", &kb()), McpViewAction::Cancel);
  assert_eq!(
    view.handle_key("left", &kb()),
    McpViewAction::Cancel,
    "back closes from the empty search"
  );
  assert_eq!(view.search.value(), "");
  let mut view = McpView::from_response(&catalog_response(), 19);
  for character in "lin".chars() {
    view.handle_key(&character.to_string(), &kb());
  }
  assert_eq!(
    view.handle_key("left", &kb()),
    McpViewAction::None,
    "left edits the search field with a caret inside"
  );
  assert_eq!(view.search.value(), "lin");
}

#[test]
fn search_ranks_identity_fields_before_descriptions() {
  let mut view = McpView::from_response(&catalog_response(), 19);
  // "github" matches the identity field first.
  for character in "github".chars() {
    view.handle_key(&character.to_string(), &kb());
  }
  let rows = frame_text(&mut view);
  let selected = rows
    .iter()
    .find(|row| row.starts_with('>'))
    .expect("selected row");
  assert!(
    selected.starts_with("> GitHub"),
    "identity ranks first: {selected} (all: {rows:?})"
  );
  // The alias band: "linear-app" finds Linear.
  let mut view = McpView::from_response(&catalog_response(), 19);
  for character in "linear-app".chars() {
    view.handle_key(&character.to_string(), &kb());
  }
  let rows = frame_text(&mut view);
  assert!(
    rows.iter().any(|row| row.contains("Linear")),
    "alias band: {rows:?}"
  );
  // Every token must match: "linear github" matches nothing.
  let mut view = McpView::from_response(&catalog_response(), 19);
  for character in "linear github".chars() {
    view.handle_key(&character.to_string(), &kb());
  }
  let rows = frame_text(&mut view);
  assert!(rows
    .iter()
    .any(|row| row == "  No matching services. Add one with `eukhe mcp add`"));
}

#[test]
fn search_scores_match_the_ts_bands() {
  let data = json!({
      "connections": [],
      "services": [
          {
              "serviceId": "linear", "label": "Linear",
              "connectionStatus": "not_connected", "connectable": true,
              "usesOAuth": true, "source": "catalog", "connectionIds": [],
              "pasteToken": false, "aliases": [], "description": "linear one"
          },
          {
              "serviceId": "linear-support", "label": "linear-support",
              "connectionStatus": "not_connected", "connectable": true,
              "usesOAuth": true, "source": "catalog", "connectionIds": [],
              "pasteToken": false, "aliases": [], "description": "x"
          }
      ]
  });
  let view = McpView::from_response(&data, 19);
  let row = |id: &str| {
    view
      .rows
      .iter()
      .find(|row| row.target() == id)
      .expect("row")
  };
  // The exact band.
  assert_eq!(row_search_score(row("linear"), "linear"), Some(SCORE_EXACT));
  // The prefix band: "linear" prefixes both; the remaining-length
  // tiebreak scores the longer label.
  assert_eq!(
    row_search_score(row("linear-support"), "linear"),
    Some(SCORE_PREFIX + 8.0 * 0.01)
  );
  // The description band only when no identity field matched: a
  // word-start match there outranks a substring match.
  let github = json!({
      "serviceId": "github", "label": "GitHub", "aliases": [],
      "description": "timelinearity charts"
  });
  let github = McpServiceRow::from_value(&github).expect("row");
  assert_eq!(
    row_search_score(&github, "linear"),
    Some(SCORE_DESCRIPTION_SUBSTRING + 4.0 * 0.01)
  );
  // The subsequence fallback with its run floor: "crdb"-style
  // abbreviations match, scattered matches do not.
  let cockroach = json!({
      "serviceId": "cockroachdb", "label": "CockroachDB", "aliases": [],
      "description": "the SQL database"
  });
  let cockroach = McpServiceRow::from_value(&cockroach).expect("row");
  let score = row_search_score(&cockroach, "crdb");
  assert!(score.is_some(), "the tight abbreviation matches");
  assert_eq!(
    row_search_score(&cockroach, "cxxx"),
    None,
    "the scattered match is rejected"
  );
  // The sum: a two-token query sums each token's best field score.
  let notion = json!({
      "serviceId": "notion", "label": "Notion", "aliases": [],
      "description": "Notion workflows."
  });
  let notion = McpServiceRow::from_value(&notion).expect("row");
  assert_eq!(
    row_search_score(&notion, "notion workflows"),
    Some(SCORE_EXACT + SCORE_DESCRIPTION_WORD_START)
  );
}

#[test]
fn the_empty_roster_renders_the_empty_message() {
  let mut view = McpView::from_response(&json!({}), 19);
  let rows = frame_text(&mut view);
  let message = rows
    .iter()
    .position(|row| row == "  No external services available")
    .expect("the empty message");
  assert_eq!(rows[message + 1], "", "the blank row before the hint");
  assert_eq!(
    rows[message + 2],
    " up/down navigate - Esc close",
    "no action filler in the hint (TS)"
  );
  // A query with no matches.
  let mut view = McpView::from_response(&catalog_response(), 19);
  for character in "zzz".chars() {
    view.handle_key(&character.to_string(), &kb());
  }
  let rows = frame_text(&mut view);
  assert!(rows
    .iter()
    .any(|row| row == "  No matching services. Add one with `eukhe mcp add`"));
  assert!(
    rows.iter().any(|row| row.contains("Esc close")),
    "the hint still renders: {rows:?}"
  );
}

#[test]
fn typing_filters_by_label_and_alias() {
  let mut view = McpView::from_response(&catalog_response(), 19);
  for character in "linear".chars() {
    view.handle_key(&character.to_string(), &kb());
  }
  let rows = frame_text(&mut view);
  assert!(
    rows.iter().any(|row| row.contains("Linear")),
    "filtered row: {rows:?}"
  );
  assert!(
    !rows.iter().any(|row| row.contains("Notion")),
    "non-match filtered out: {rows:?}"
  );
  assert_eq!(
    view.handle_key("enter", &kb()),
    McpViewAction::Select {
      server: "linear".to_string(),
      label: "Linear".to_string(),
    },
    "Enter applies the surviving match"
  );
  view.paste("-app");
  let rows = frame_text(&mut view);
  assert!(
    rows.iter().any(|row| row.starts_with("> Linear")),
    "the alias still matches after the paste: {rows:?}"
  );
}

#[test]
fn scoring_measures_utf16_units_like_ts() {
  // The prefix tiebreak: the rest after the emoji prefix is one
  // more emoji -- TWO UTF-16 units, not one char (TS `.length`).
  assert_eq!(
    identity_match_score("\u{1f600}\u{1f600}", "\u{1f600}"),
    Some(SCORE_PREFIX + 2.0 * 0.01),
    "the prefix remainder counts UTF-16 units"
  );
  assert_eq!(
    identity_match_score("\u{1f600}xy", "y"),
    Some(SCORE_SUBSTRING + 3.0 * 0.01),
    "the substring position is a UTF-16 unit index"
  );
  let haystack: Vec<u16> = "\u{1f600}x a".encode_utf16().collect();
  let token: Vec<u16> = "\u{1f600}a".encode_utf16().collect();
  assert_eq!(
    subsequence_match_score(&haystack, &token),
    Some(SCORE_SUBSEQUENCE + 2.0 * 2.0),
    "the subsequence span counts UTF-16 units (last 4 - first 0 + 1 - len 3 = 2)"
  );
}

#[test]
fn the_empty_state_needs_its_window_budget() {
  let data = json!({ "connections": [], "services": [] });
  let mut view = McpView::from_response(&data, 5);
  let rows = frame_text(&mut view);
  assert!(rows.len() <= 5, "the too-short empty frame fits: {rows:?}");
  assert!(
    !rows.iter().any(|row| row.contains("No external services")),
    "the message stays behind its budget: {rows:?}"
  );
  // Once the viewport budgets the two rows, the message rides.
  let mut view = McpView::from_response(&data, 6);
  let rows = frame_text(&mut view);
  assert!(
    rows.iter().any(|row| row.contains("No external services")),
    "the message renders inside its budget: {rows:?}"
  );
  assert!(rows.len() <= 6, "the empty frame fits: {rows:?}");
}

#[test]
fn narrow_rows_shorten_the_trailing_status() {
  let theme = theme();
  // Width 24: the trailing budget is 17, so the 19-wide status
  // SHORTENS with the ellipsis instead of dropping off the row.
  let row = crate::menu_panel::menu_row(
    &theme,
    24,
    vec![Span::raw("CockroachDB")],
    &[crate::menu_panel::MenuSegment::themed(
      ThemeColor::Success,
      "Connected - 12 tools",
    )],
    true,
  );
  let text = row
    .iter()
    .map(|span| span.content.as_str())
    .collect::<String>();
  assert_eq!(
    crate::width::str_width(text.trim_end()),
    24,
    "the row stays exactly the width: {text:?}"
  );
  assert!(
    text.contains("..."),
    "the status shortens with the ellipsis: {text:?}"
  );
  assert!(
    text.contains("Connected"),
    "the shortened status stays on the row: {text:?}"
  );
}

#[test]
fn set_search_filters_to_the_typed_partial() {
  let mut view = McpView::from_response(&catalog_response(), 19);
  view.set_search("lin");
  assert_eq!(view.search.cursor(), 3, "the caret sits after lin");
  view.handle_key("e", &kb());
  assert_eq!(view.search.value(), "line");
  let rows = frame_text(&mut view);
  assert!(
    rows.iter().any(|row| row.contains("Linear")),
    "the partial keeps the matching service: {rows:?}"
  );
  assert!(
    !rows.iter().any(|row| row.contains("GitHub")),
    "the non-matching rows drop: {rows:?}"
  );
  assert_eq!(
    view.handle_key("enter", &kb()),
    McpViewAction::Select {
      server: "linear".to_string(),
      label: "Linear".to_string(),
    },
    "Enter applies the surviving match"
  );
}
