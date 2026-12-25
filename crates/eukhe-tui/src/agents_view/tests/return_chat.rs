use super::*;

#[test]
fn escape_returns_to_the_chat_the_view_was_entered_from() {
  let mut mode = mode_with_parent_and_child();
  mode.options.return_active_session_id = Some("p-live".to_string());
  mode.rebuild_rows();
  let selected_row_identity = mode.selected_identity.clone().unwrap_or_default();
  let selected_key = mode.selected_key.clone().unwrap_or_default();
  mode.handle_key("escape");
  assert_eq!(
    mode.opened,
    Some(OpenedRow {
      selection: SessionSelection::Attach("p-live".to_string()),
      expanded_ancestors: Vec::new(),
      selected_row_identity,
      selected_key,
      rlm_depth: Some(0),
      has_children: true,
      status_message: None,
      cwd: None,
    })
  );
  assert!(!mode.running);
}

#[test]
fn escape_without_a_return_chat_exits_the_view() {
  let mut mode = mode_with_parent_and_child();
  mode.handle_key("escape");
  assert_eq!(mode.opened, None);
  assert!(!mode.running);
}

#[test]
fn opening_another_session_leaves_the_return_chat() {
  let mut back = mode_with_parent_and_child();
  back.options.return_active_session_id = Some("p-live".to_string());
  back.rebuild_rows();
  back.handle_key("escape");
  let mut same = mode_with_parent_and_child();
  same.options.return_active_session_id = Some("p-live".to_string());
  same.handle_key("enter");
  let mut other = mode_with_parent_and_child();
  other.options.return_active_session_id = Some("c-live".to_string());
  other.handle_key("enter");
  let mut startup = mode_with_parent_and_child();
  startup.handle_key("enter");
  assert_eq!(
    (
      back.left_return_chat(),
      same.left_return_chat(),
      other.left_return_chat(),
      startup.left_return_chat(),
    ),
    (None, None, Some("c-live".to_string()), None)
  );
}
