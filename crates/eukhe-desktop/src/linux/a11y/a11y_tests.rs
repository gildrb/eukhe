use super::*;

#[test]
fn a_press_takes_an_activation_never_an_unrelated_action() {
  let names = ["buffer.delete-line", "Do Default"];
  assert_eq!(activation(&names, Toggle::No), Some(1));
  let swatch = ["select", "activate"];
  assert_eq!(activation(&swatch, Toggle::No), Some(1));
  assert_eq!(activation(&["select"], Toggle::No), Some(0));
  assert_eq!(activation(&["check"], Toggle::No), None);
  assert_eq!(activation(&["check"], Toggle::Yes), Some(0));
  assert_eq!(activation(&["click_ancestor"], Toggle::No), Some(0));
}

#[test]
fn an_element_with_unread_labels_gets_no_identity() {
  let read = |title: Option<&str>| Read {
    native_role: Some("push button".to_owned()),
    title: title.map(str::to_owned),
    description: Some(String::new()),
    value: None,
    state: Some(StateSet::new(State::Enabled)),
    bounds: None,
    actions: Vec::new(),
    child_count: Some(0),
    children: Completeness::Whole,
    unread_children: Unread::Count(0),
  };
  let whole = props(read(Some("OK")));
  assert_eq!(whole.role, AxRole::Button);
  assert_eq!(whole.label(), Some("OK"));
  assert!(whole.identity.is_some());
  assert_eq!(whole.fields, Completeness::Whole);
  assert_eq!(whole.availability, Availability::Enabled);
  let partial = props(read(None));
  assert_eq!(partial.identity, None);
  assert_eq!(partial.label_read, Completeness::Partial);
  assert_eq!(partial.fields, Completeness::Partial);
}
