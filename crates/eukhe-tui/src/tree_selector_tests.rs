use super::*;
use crate::theme::{ColorMode, Theme};
use serde_json::{json, Value};

/// A selector over one visible user-message node (the default tree
/// filter hides settings-class entries, so the pane's fixtures ride
/// the same `wire_chain` user-message shape as the deep-tree tests).
fn selector() -> TreeSelector {
  TreeSelector::new(&wire_chain(1), 40, false, FilterMode::Default)
    .expect("a selector over one node")
}

fn frame_text(frame: &[Line]) -> String {
  frame
    .iter()
    .map(|line| {
      line
        .iter()
        .map(|span| span.content.as_str())
        .collect::<String>()
    })
    .collect::<Vec<_>>()
    .join("\n")
}

/// The tree hint's label, filter, cycle, and time keys render from
/// the effective bindings (TS composes them from `keyText`): the
/// defaults match TS's stock string byte for byte, and a user
/// override moves the hint with the handler instead of leaving the
/// stale default behind.
#[test]
fn tree_hint_renders_the_effective_bindings() {
  let theme = Theme::builtin("forge", ColorMode::TrueColor);
  let kb = KeybindingsManager::new();
  let text = frame_text(&selector().render(&theme, 200, &kb));
  assert!(
            text.contains(
                "  up/down: move. left/right: page. ^left/^right or Alt+left/Alt+right: fold/branch. Shift+L: label. Ctrl+D/Ctrl+T/Ctrl+U/Ctrl+L/Ctrl+A: filters (Ctrl+O/Shift+Ctrl+O cycle). Shift+T: label time"
            ),
            "{text}"
        );
  let mut cfg = crate::keybindings::KeybindingsConfig::new();
  cfg.insert("app.tree.editLabel".to_string(), vec!["ctrl+b".to_string()]);
  cfg.insert(
    "app.tree.filter.noTools".to_string(),
    vec!["ctrl+y".to_string()],
  );
  let kb = KeybindingsManager::with_user_bindings(&cfg);
  let text = frame_text(&selector().render(&theme, 200, &kb));
  assert!(text.contains("Ctrl+B: label"), "{text}");
  assert!(
    text.contains("Ctrl+D/Ctrl+Y/Ctrl+U/Ctrl+L/Ctrl+A: filters"),
    "{text}"
  );
  assert!(!text.contains("Shift+L: label"), "{text}");
}

/// An override that empties a tree binding drops its key, and a
/// part whose every binding is empty drops its whole segment -- the
/// hint never shows a blank slot or an unlabelled action.
#[test]
fn tree_hint_drops_unbound_keys_and_segments() {
  let theme = Theme::builtin("forge", ColorMode::TrueColor);
  // One emptied filter drops its key from the key run.
  let mut cfg = crate::keybindings::KeybindingsConfig::new();
  cfg.insert("app.tree.filter.noTools".to_string(), Vec::new());
  let kb = KeybindingsManager::with_user_bindings(&cfg);
  let text = frame_text(&selector().render(&theme, 200, &kb));
  assert!(
    text.contains("Ctrl+D/Ctrl+U/Ctrl+L/Ctrl+A: filters ("),
    "the emptied filter leaves no blank slot: {text}"
  );
  assert!(!text.contains("//"), "no empty key slot: {text}");
  // Both cycle keys emptied drops the cycle suffix.
  let mut cfg = crate::keybindings::KeybindingsConfig::new();
  for id in [
    "app.tree.filter.cycleForward",
    "app.tree.filter.cycleBackward",
  ] {
    cfg.insert(id.to_string(), Vec::new());
  }
  let kb = KeybindingsManager::with_user_bindings(&cfg);
  let text = frame_text(&selector().render(&theme, 200, &kb));
  assert!(
    text.contains("Ctrl+D/Ctrl+T/Ctrl+U/Ctrl+L/Ctrl+A: filters."),
    "the cycle suffix drops with its keys: {text}"
  );
  assert!(!text.contains("cycle"), "{text}");
  // Every filter plus the label key emptied drops the whole
  // filter and label segments; the time part stays.
  let mut cfg = crate::keybindings::KeybindingsConfig::new();
  for id in [
    "app.tree.filter.default",
    "app.tree.filter.noTools",
    "app.tree.filter.userOnly",
    "app.tree.filter.labeledOnly",
    "app.tree.filter.all",
  ] {
    cfg.insert(id.to_string(), Vec::new());
  }
  cfg.insert("app.tree.editLabel".to_string(), Vec::new());
  let kb = KeybindingsManager::with_user_bindings(&cfg);
  let text = frame_text(&selector().render(&theme, 200, &kb));
  assert!(!text.contains("filters"), "{text}");
  assert!(!text.contains("label."), "{text}");
  assert!(text.contains("Shift+T: label time"), "{text}");
}

/// The summarize pane's select/back pair and the input panes'
/// save/cancel pair render from the effective bindings: each
/// segment carries its binding's FIRST key (tui.select.cancel
/// defaults to escape and ctrl+c; the one-line hint names the
/// primary), and an override that empties a binding drops its
/// segment instead of advertising the default key.
#[test]
fn inner_pane_hints_render_the_effective_bindings() {
  let theme = Theme::builtin("forge", ColorMode::TrueColor);
  let kb = KeybindingsManager::new();
  let mut sel = selector();
  sel.handle_key(&kb, "enter");
  let text = frame_text(&sel.render(&theme, 120, &kb));
  assert!(text.contains("  Enter select  Esc back"), "{text}");
  let mut cfg = crate::keybindings::KeybindingsConfig::new();
  cfg.insert("tui.select.confirm".to_string(), vec!["ctrl+m".to_string()]);
  let kb = KeybindingsManager::with_user_bindings(&cfg);
  let mut sel = selector();
  sel.handle_key(&kb, "ctrl+m");
  let text = frame_text(&sel.render(&theme, 120, &kb));
  assert!(text.contains("  Ctrl+M select  Esc back"), "{text}");
  // An emptied cancel binding drops the back segment: the hint
  // keeps the confirm segment alone, never the default Esc.
  let mut cfg = crate::keybindings::KeybindingsConfig::new();
  cfg.insert("tui.select.cancel".to_string(), Vec::new());
  let kb = KeybindingsManager::with_user_bindings(&cfg);
  let mut sel = selector();
  sel.handle_key(&kb, "enter");
  let text = frame_text(&sel.render(&theme, 120, &kb));
  assert!(text.contains("  Enter select\n"), "{text}");
  assert!(!text.contains("Esc back"), "{text}");
}

/// Every non-intercepted key reaches the label input: the typed
/// space lands, ctrl+w deletes the trailing word, ctrl+u clears the
/// draft.
#[test]
fn label_input_edits_through_the_full_key_grammar() {
  let theme = Theme::builtin("forge", ColorMode::TrueColor);
  let kb = KeybindingsManager::new();
  let mut sel = selector();
  sel.handle_key(&kb, "shift+l");
  for key in ["a", "b", "space", "c", "d"] {
    sel.handle_key(&kb, key);
  }
  let text = frame_text(&sel.render(&theme, 120, &kb));
  assert!(text.contains("ab cd"), "the typed space lands: {text}");
  sel.handle_key(&kb, "ctrl+w");
  let text = frame_text(&sel.render(&theme, 120, &kb));
  assert!(
    text.contains("ab "),
    "ctrl+w deletes the trailing word: {text}"
  );
  sel.handle_key(&kb, "ctrl+u");
  let action = sel.handle_key(&kb, "enter");
  assert_eq!(
    action,
    TreeSelectorAction::LabelChange {
      entry_id: "n0".to_string(),
      label: None,
    },
    "ctrl+u clears the label"
  );
  // The save hands a typed draft out (TS `onSubmit`).
  sel.handle_key(&kb, "shift+l");
  sel.handle_key(&kb, "x");
  let action = sel.handle_key(&kb, "enter");
  assert_eq!(
    action,
    TreeSelectorAction::LabelChange {
      entry_id: "n0".to_string(),
      label: Some("x".to_string()),
    }
  );
}

/// TS's custom-prompt editor (the `ExtensionEditorComponent`) hands
/// every non-intercepted key to the full editor grammar.
#[test]
fn custom_prompt_edits_through_the_full_key_grammar() {
  let theme = Theme::builtin("forge", ColorMode::TrueColor);
  let kb = KeybindingsManager::new();
  let mut sel = selector();
  // Enter opens the summarize choice; its third option opens the
  // custom-prompt editor.
  sel.handle_key(&kb, "enter");
  sel.handle_key(&kb, "down");
  sel.handle_key(&kb, "down");
  sel.handle_key(&kb, "enter");
  for key in ["s", "u", "m", "space", "i", "t"] {
    sel.handle_key(&kb, key);
  }
  let text = frame_text(&sel.render(&theme, 120, &kb));
  assert!(text.contains("sum it"), "the typed space lands: {text}");
  sel.handle_key(&kb, "ctrl+w");
  let text = frame_text(&sel.render(&theme, 120, &kb));
  assert!(
    text.contains("sum "),
    "ctrl+w deletes the trailing word: {text}"
  );
  // Enter submits the trimmed instructions (TS `onSubmit`).
  let action = sel.handle_key(&kb, "enter");
  assert_eq!(
    action,
    TreeSelectorAction::Navigate {
      target_id: "n0".to_string(),
      summarize: true,
      custom_instructions: Some("sum".to_string()),
    }
  );
  let mut sel = selector();
  sel.handle_key(&kb, "enter");
  sel.handle_key(&kb, "down");
  sel.handle_key(&kb, "down");
  sel.handle_key(&kb, "enter");
  for key in ["o", "l", "d"] {
    sel.handle_key(&kb, key);
  }
  sel.handle_key(&kb, "escape");
  sel.handle_key(&kb, "enter");
  sel.handle_key(&kb, "b");
  let action = sel.handle_key(&kb, "enter");
  assert_eq!(
    action,
    TreeSelectorAction::Navigate {
      target_id: "n0".to_string(),
      summarize: true,
      custom_instructions: Some("b".to_string()),
    },
    "the reopened editor starts empty, so the draft is exactly the new keystroke"
  );
}

/// A paste lands in the active input (TS routes the raw data to the
/// open `Input`): the label editor takes it, the tree search appends
/// it, and the summarize choice list consumes it.
#[test]
fn a_paste_reaches_the_open_input() {
  let kb = KeybindingsManager::new();
  // The label input.
  let mut sel = selector();
  sel.handle_key(&kb, "shift+l");
  sel.paste("renamed");
  let value = if let Mode::LabelInput { input, .. } = &sel.mode {
    input.value().to_string()
  } else {
    panic!("the label input stays open")
  };
  assert_eq!(value, "renamed");
  sel.handle_key(&kb, "escape");
  // The tree search appends it.
  sel.paste("chain");
  assert_eq!(sel.list.search_query(), "chain");
  // The summarize choice list consumes it (a fresh selector, the
  // search-filtered list above has no confirm target).
  let mut sel = selector();
  sel.handle_key(&kb, "enter");
  assert!(matches!(sel.mode, Mode::Summarize { .. }));
  sel.paste("ignored");
  assert_eq!(sel.list.search_query(), "");
}

/// The label pane draws its caret at the cursor (TS `Input.render`'s
/// reversed cell): two lefts after "abc" put it on the "b".
#[test]
fn label_input_draws_the_caret_at_the_cursor() {
  let theme = Theme::builtin("forge", ColorMode::TrueColor);
  let kb = KeybindingsManager::new();
  let mut sel = selector();
  sel.handle_key(&kb, "shift+l");
  for key in ["a", "b", "c", "left", "left"] {
    sel.handle_key(&kb, key);
  }
  let frame = sel.render(&theme, 120, &kb);
  let is_caret = |span: &crate::Span| {
    span
      .style
      .add_modifier
      .contains(crate::style::Modifier::REVERSED)
  };
  let row = frame
    .iter()
    .find(|line| line.iter().any(is_caret))
    .expect("the label row draws a caret");
  let at = row.iter().position(is_caret).expect("the caret cell");
  let before: String = row[..at].iter().map(|span| span.content.as_str()).collect();
  assert_eq!((before.as_str(), row[at].content.as_str()), ("  a", "b"));
}

/// The `get_session_tree` wire payload of a linear chain of user
/// messages `n0..n{depth-1}`, leaf at the far end.
fn wire_chain(depth: usize) -> Value {
  let mut flat_nodes = Vec::with_capacity(depth);
  let mut parent: Option<String> = None;
  for step in 0..depth {
    let id = format!("n{step}");
    flat_nodes.push(json!({
        "entry": {
            "type": "message",
            "id": id,
            "parentId": parent,
            "timestamp": "2024-01-01T00:00:00.000Z",
            "message": {
                "role": "user",
                "content": format!("m{step}"),
                "timestamp": 0,
            },
        },
    }));
    parent = Some(id);
  }
  json!({
      "flatNodes": flat_nodes,
      "leafId": format!("n{}", depth - 1),
  })
}

/// One cycle-only or cycle-plus-clean-roots payload, with `leaf` as
/// the reported leaf.
fn wire_parents(leaf: &str) -> Value {
  json!({
      "flatNodes": [
          {
              "entry": {
                  "type": "message", "id": "a", "parentId": "b",
                  "timestamp": "2024-01-01T00:00:00.000Z",
                  "message": { "role": "user", "content": "a", "timestamp": 0 },
              },
          },
          {
              "entry": {
                  "type": "message", "id": "b", "parentId": "a",
                  "timestamp": "2024-01-01T00:00:01.000Z",
                  "message": { "role": "user", "content": "b", "timestamp": 0 },
              },
          },
          {
              "entry": {
                  "type": "message", "id": "r", "parentId": null,
                  "timestamp": "2024-01-01T00:00:02.000Z",
                  "message": { "role": "user", "content": "r", "timestamp": 0 },
              },
          },
          {
              "entry": {
                  "type": "message", "id": "c", "parentId": "r",
                  "timestamp": "2024-01-01T00:00:03.000Z",
                  "message": { "role": "user", "content": "c", "timestamp": 0 },
              },
          },
      ],
      "leafId": leaf,
  })
}

fn rows_text(selector: &TreeSelector, theme: &Theme, width: usize) -> Vec<String> {
  selector
    .render(theme, width, &KeybindingsManager::new())
    .iter()
    .map(|line| line.iter().map(|span| span.content.as_str()).collect())
    .collect()
}

#[test]
fn empty_wire_tree_returns_none() {
  // Empty data never opens the pane: the caller shows its
  // "No entries in session" note instead.
  let empty = json!({ "flatNodes": [], "leafId": null });
  assert!(
    TreeSelector::new(&empty, 40, false, FilterMode::Default).is_none(),
    "empty flatNodes must not open"
  );
  let missing = json!({ "leafId": null });
  assert!(
    TreeSelector::new(&missing, 40, false, FilterMode::Default).is_none(),
    "missing flatNodes must not open"
  );
}

#[test]
fn deep_wire_chain_opens_and_renders() {
  let data = wire_chain(30_000);
  let selector =
    TreeSelector::new(&data, 24, false, FilterMode::Default).expect("deep chain opens");
  assert_eq!(selector.current_leaf_id(), Some("n29999"));
  let theme = Theme::builtin("forge", ColorMode::TrueColor);
  let text = rows_text(&selector, &theme, 80);
  assert!(
    text.iter().any(|row| row.contains("(30000/30000)")),
    "counter: {text:?}"
  );
  assert!(
    text.iter().any(|row| row.contains("m29999")),
    "leaf row rendered: {text:?}"
  );
}

#[test]
fn single_wire_node_renders() {
  let data = wire_chain(1);
  let selector =
    TreeSelector::new(&data, 24, false, FilterMode::Default).expect("single node opens");
  assert_eq!(selector.current_leaf_id(), Some("n0"));
  let theme = Theme::builtin("forge", ColorMode::TrueColor);
  let text = rows_text(&selector, &theme, 40);
  assert!(text.iter().any(|row| row.contains("user: m0")), "{text:?}");
  assert!(text.iter().any(|row| row.contains("(1/1)")), "{text:?}");
}

#[test]
fn zero_terminal_rows_and_zero_width_render() {
  // A zero-size terminal geometry must render, not panic: the pane
  // clamps its border and truncates every row to the budget.
  let data = wire_chain(2);
  let selector = TreeSelector::new(&data, 0, false, FilterMode::Default)
    .expect("selector opens at zero terminal rows");
  let theme = Theme::builtin("forge", ColorMode::TrueColor);
  let rows = selector.render(&theme, 0, &KeybindingsManager::new());
  assert_ne!(rows.len(), 0);
  let rows = selector.render(&theme, 1, &KeybindingsManager::new());
  assert_ne!(rows.len(), 0);
}

#[test]
fn parent_cycles_terminate() {
  let cycle_only = json!({
      "flatNodes": [
          {
              "entry": {
                  "type": "message", "id": "a", "parentId": "b",
                  "timestamp": "2024-01-01T00:00:00.000Z",
                  "message": { "role": "user", "content": "a", "timestamp": 0 },
              },
          },
          {
              "entry": {
                  "type": "message", "id": "b", "parentId": "a",
                  "timestamp": "2024-01-01T00:00:01.000Z",
                  "message": { "role": "user", "content": "b", "timestamp": 0 },
              },
          },
      ],
      "leafId": "a",
  });
  assert!(TreeSelector::new(&cycle_only, 24, false, FilterMode::Default).is_none());
  let theme = Theme::builtin("forge", ColorMode::TrueColor);
  for leaf in ["c", "a"] {
    let selector = TreeSelector::new(&wire_parents(leaf), 24, false, FilterMode::Default)
      .expect("clean root survives a sibling cycle");
    assert_eq!(selector.current_leaf_id(), Some(leaf));
    let rows = selector.render(&theme, 60, &KeybindingsManager::new());
    assert_ne!(rows.len(), 0);
  }
}
