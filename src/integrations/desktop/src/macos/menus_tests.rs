use super::*;

#[allow(clippy::unnecessary_wraps, reason = "a read as the batch gives it")]
fn text(text: &str) -> Read {
  Ok(Some(Value::Text(text.to_owned())))
}

#[test]
fn an_item_reads_its_state_check_submenu_and_shortcut() {
  let values = [
    text("Save As…"),
    Ok(Some(Value::Bool(true))),
    text("✓"),
    text("S"),
    Ok(Some(Value::Int(1))),
    Ok(Some(Value::Elements(Vec::new()))),
  ];
  let item = item(&values, &["File".to_owned()]).unwrap_or_else(|| panic!("no item"));
  assert_eq!(item.path, ["File", "Save As…"]);
  assert_eq!(item.check, Check::Checked);
  assert_eq!(item.submenu, Submenu::Leaf);
  assert_eq!(item.shortcut.as_deref(), Some("shift+meta+s"));
}

#[test]
fn a_separator_is_no_item_and_a_no_command_shortcut_drops_meta() {
  assert_eq!(item(&[text("")], &[]), None);
  assert_eq!(
    shortcut(Some("x"), Some(&Ok(Some(Value::Int(4 | 8))))).as_deref(),
    Some("ctrl+x")
  );
  assert_eq!(shortcut(Some("\u{8}"), None), None);
}
