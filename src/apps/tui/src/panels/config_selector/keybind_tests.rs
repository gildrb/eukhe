use super::*;
use crate::input::keybindings::KeybindingsConfig;

fn selector() -> ConfigSelector {
  ConfigSelector::new(vec![SelectorRow::Item {
    key: "0".to_string(),
    label: "resource one".to_string(),
    checked: false,
    type_label: "mcp".to_string(),
    path: "/tmp/one".to_string(),
  }])
}

fn manager(entries: &[(&str, &[&str])]) -> KeybindingsManager {
  let mut bindings = KeybindingsConfig::new();
  for (id, keys) in entries {
    bindings.insert(
      (*id).to_string(),
      keys.iter().map(|k| (*k).to_string()).collect(),
    );
  }
  KeybindingsManager::with_user_bindings(&bindings)
}

/// TS #2493: with the default bindings ctrl+c rides
/// `tui.select.cancel` (its default includes the key), so the
/// selector CLOSES on it exactly like the TS component -- the exit
/// branch sits behind the cancel check, in the TS order.
#[test]
fn default_bindings_close_on_ctrl_c() {
  let mut selector = selector();
  let kb = KeybindingsManager::new();
  assert_eq!(
    selector.handle_key("ctrl+c", &kb),
    Some(SelectorAction::Close),
    "the cancel default owns ctrl+c first, like TS"
  );
  assert_eq!(
    selector.handle_key("escape", &kb),
    Some(SelectorAction::Close)
  );
}

/// TS #2493: the exit is a real keybinding -- remap `tui.select.cancel`
/// away from ctrl+c and the freed key now reaches `app.clear` and
/// EXITS instead of closing (the pre-fix literal ignored the table).
#[test]
fn a_remapped_cancel_routes_ctrl_c_to_the_exit_binding() {
  let mut selector = selector();
  let kb = manager(&[("tui.select.cancel", &["escape"])]);
  assert_eq!(
    selector.handle_key("ctrl+c", &kb),
    Some(SelectorAction::Exit),
    "the freed ctrl+c now rides app.clear and exits"
  );
  assert_eq!(
    selector.handle_key("escape", &kb),
    Some(SelectorAction::Close)
  );
}

/// A remapped `app.clear` exits on its own key while ctrl+c keeps
/// closing through the cancel default.
#[test]
fn a_remapped_app_clear_exits_on_its_own_key() {
  let mut selector = selector();
  let kb = manager(&[("app.clear", &["ctrl+q"])]);
  assert_eq!(
    selector.handle_key("ctrl+q", &kb),
    Some(SelectorAction::Exit),
    "the remapped app.clear key exits"
  );
  assert_eq!(
    selector.handle_key("ctrl+c", &kb),
    Some(SelectorAction::Close),
    "the cancel default still owns ctrl+c"
  );
}

/// A rebound `tui.editor.deleteCharBackward` moves with the table
/// (TS the search `Input`'s binding): the remapped key edits the
/// filter and the freed key no longer deletes.
#[test]
fn a_remapped_backspace_binding_edits_the_filter() {
  let mut selector = selector();
  let kb = manager(&[("tui.editor.deleteCharBackward", &["ctrl+h"])]);
  for key in ["a", "b"] {
    selector.handle_key(key, &kb);
  }
  selector.handle_key("ctrl+h", &kb);
  assert_eq!(selector.query(), "a", "the remapped binding deletes");
  selector.handle_key("backspace", &kb);
  assert_eq!(
    selector.query(),
    "a",
    "the freed backspace matches no binding and never edits"
  );
}

/// With both bindings remapped away from ctrl+c the key is a plain
/// no-op (a control character never edits the filter): nothing
/// hard-codes it anymore.
#[test]
fn ctrl_c_is_a_noop_once_both_bindings_move_off_it() {
  let mut selector = selector();
  let kb = manager(&[
    ("tui.select.cancel", &["escape"]),
    ("app.clear", &["ctrl+q"]),
  ]);
  assert_eq!(
    selector.handle_key("ctrl+c", &kb),
    None,
    "ctrl+c matches no binding and never reaches the filter"
  );
  assert_eq!(selector.query(), "", "the control key edited nothing");
}
