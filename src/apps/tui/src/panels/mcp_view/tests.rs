use super::*;
use crate::input::keybindings::KeybindingsManager;
use crate::preferences::theme::{ColorMode, Theme};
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
  let mut view = McpView::from_response(&catalog_response(), 19);
  for character in "linear-app".chars() {
    view.handle_key(&character.to_string(), &kb());
  }
  let rows = frame_text(&mut view);
  assert!(
    rows.iter().any(|row| row.contains("Linear")),
    "alias band: {rows:?}"
  );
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
fn long_matches_cannot_cross_search_categories() {
  let padding = "x".repeat(12_000);
  let data = json!({"services": [
    {"serviceId": "inside", "description": "timelinearity"},
    {"serviceId": "hint", "setupHint": "Requires Linear"},
    {"serviceId": "gaps", "label": format!("lin{padding}ear")},
    {"serviceId": "embedded", "label": format!("{padding}linear")},
    {"serviceId": "word", "label": "Team Linear"},
    {"serviceId": "long", "label": format!("linear{padding}")},
    {"serviceId": "short", "label": "linear-app"},
    {"serviceId": "alias", "aliases": ["linear"]},
    {"serviceId": "linear"}
  ]});
  let mut view = McpView::from_response(&data, 19);
  view.set_search("Linear");
  let servers: Vec<_> = view
    .filtered
    .iter()
    .map(|&i| view.rows[i].target())
    .collect();
  assert_eq!(
    servers,
    ["alias", "linear", "short", "long", "word", "embedded", "gaps", "hint", "inside"]
  );
}

#[test]
fn all_identity_matches_beat_a_description_even_with_an_exact_name() {
  let data = json!({"services": [
    {"serviceId": "notion", "description": "Notion workflows."},
    {"serviceId": "both", "label": "MyNotion MyWorkflows"},
    {"serviceId": "missing", "label": "Notion"}
  ]});
  let mut view = McpView::from_response(&data, 19);
  for query in ["notion workflows", "workflows notion"] {
    view.set_search(query);
    assert_eq!(view.selected_server(), Some("both"));
    view.handle_key("down", &kb());
    assert_eq!(view.selected_server(), Some("notion"));
    view.handle_key("down", &kb());
    assert_eq!(view.selected_server(), Some("notion"));
  }
}

#[test]
fn ordered_abbreviations_rank_by_gaps_without_requiring_adjacent_letters() {
  let data = json!({"services": [
    {"serviceId": "scattered", "label": "C-R-D-B"},
    {"serviceId": "cockroachdb", "label": "CockroachDB"},
    {"serviceId": "compact", "label": "CR-DB"},
    {"serviceId": "reversed", "label": "C-R-B-D"}
  ]});
  let mut view = McpView::from_response(&data, 19);
  view.set_search("crdb");
  assert_eq!(view.selected_server(), Some("compact"));
  view.handle_key("down", &kb());
  assert_eq!(view.selected_server(), Some("scattered"));
  view.handle_key("down", &kb());
  assert_eq!(view.selected_server(), Some("cockroachdb"));
  view.handle_key("down", &kb());
  assert_eq!(view.selected_server(), Some("cockroachdb"));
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
fn ties_use_utf16_distances_then_catalog_order() {
  let data = json!({"services": [
    {"serviceId": "wide", "label": "ab\u{1f600}", "aliases": ["\u{1f600}xcd", "ef\u{1f600}g"]},
    {"serviceId": "narrow", "label": "abx", "aliases": ["xxcd", "efxg"]},
    {"serviceId": "equal", "label": "abxx", "aliases": ["xxxcd", "efxxg"]}
  ]});
  let mut view = McpView::from_response(&data, 19);
  for query in ["ab", "cd", "efg"] {
    view.set_search(query);
    assert_eq!(view.selected_server(), Some("narrow"), "{query}");
    view.handle_key("down", &kb());
    assert_eq!(view.selected_server(), Some("wide"), "{query}");
    view.handle_key("down", &kb());
    assert_eq!(view.selected_server(), Some("equal"), "{query}");
  }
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
  let mut view = McpView::from_response(&data, 6);
  let rows = frame_text(&mut view);
  assert!(
    rows.iter().any(|row| row.contains("No external services")),
    "the message renders inside its budget: {rows:?}"
  );
  assert!(rows.len() <= 6, "the empty frame fits: {rows:?}");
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
