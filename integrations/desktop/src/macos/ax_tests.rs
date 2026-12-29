use super::*;

fn values(entries: &[(usize, Read)], read: NodeRead) -> NodeValues {
  let range = read.attributes();
  let mut values: Vec<Read> = vec![Err(AxCode::NoValue); range.len()];
  for (index, value) in entries {
    values[index - range.start] = value.clone();
  }
  NodeValues {
    values,
    first: range.start,
  }
}

#[allow(clippy::unnecessary_wraps, reason = "a read as the batch gives it")]
fn text(text: &str) -> Read {
  Ok(Some(Value::Text(text.to_owned())))
}

fn read(entries: &[(usize, Read)]) -> Result<AxProps, Error> {
  props(
    &values(entries, NodeRead::Props),
    0,
    WalkBounds::Read,
    Vec::new(),
    |_| Ok(None),
  )
}

#[test]
fn a_button_reads_its_title_value_state_and_bounds() {
  let props = read(&[
    (ROLE, text("AXButton")),
    (TITLE, text("Press me")),
    (ENABLED, Ok(Some(Value::Bool(false)))),
    (POSITION, Ok(Some(Value::Point { x: 10.0, y: 20.0 }))),
    (
      SIZE,
      Ok(Some(Value::Size {
        width: 80.0,
        height: 24.0,
      })),
    ),
  ])
  .unwrap_or_else(|error| panic!("{error}"));
  assert_eq!(props.role, Role::Button);
  assert_eq!(props.title.as_deref(), Some("Press me"));
  assert_eq!(props.availability, Availability::Disabled);
  assert_eq!(props.bounds.map(|bounds| bounds.center().x), Some(50.0));
  assert_eq!(props.label_read, Completeness::Whole);
  assert_eq!(props.fields, Completeness::Whole);
}

#[test]
fn an_unlabelled_window_button_takes_its_subrole_name() {
  let props = read(&[(ROLE, text("AXButton")), (SUBROLE, text("AXCloseButton"))])
    .unwrap_or_else(|error| panic!("{error}"));
  assert_eq!(props.label(), Some("close"));
}

#[test]
fn a_field_without_a_label_uses_its_placeholder() {
  let props = read(&[(ROLE, text("AXTextField")), (PLACEHOLDER, text("Name"))])
    .unwrap_or_else(|error| panic!("{error}"));
  assert_eq!(props.label(), Some("Name"));
}

#[test]
fn an_unanswered_identifying_field_leaves_no_identity() {
  let props = read(&[
    (ROLE, text("AXButton")),
    (HELP, Err(AxCode::CannotComplete)),
  ])
  .unwrap_or_else(|error| panic!("{error}"));
  assert_eq!(props.identity, None);
  assert_eq!(props.fields, Completeness::Partial);
  // AppKit fails some attributes on every read: that is an answer.
  let props = read(&[(ROLE, text("AXButton")), (HELP, Err(AxCode::Failure))])
    .unwrap_or_else(|error| panic!("{error}"));
  assert!(props.identity.is_some());
}

#[test]
fn a_gone_element_is_vanished_and_an_untrusted_process_is_refused() {
  assert_eq!(
    read(&[(ROLE, Err(AxCode::InvalidElement))]).err(),
    Some(Error::Refused(Refusal::Vanished))
  );
  assert_eq!(
    read(&[(ROLE, Err(AxCode::ApiDisabled))]).err(),
    Some(Error::Refused(Refusal::NotPermitted {
      permission: Permission::Accessibility
    }))
  );
}

#[test]
fn numbers_print_at_their_stored_precision() {
  assert_eq!(
    stringify(&Value::Float(f64::from(0.185f32), Width::Single)).as_deref(),
    Some("0.185")
  );
  assert_eq!(stringify(&Value::Int(1)).as_deref(), Some("1"));
  assert_eq!(
    stringify(&Value::Range {
      location: 0,
      length: 1
    }),
    None
  );
}

#[test]
fn a_write_the_app_did_not_answer_may_have_landed() {
  assert!(matches!(
    after_send(AxCode::CannotComplete, "pressing"),
    Error::Unverified(Unverified::AxUnconfirmed { .. })
  ));
  assert!(matches!(
    after_send(AxCode::ActionUnsupported, "pressing"),
    Error::Refused(Refusal::Ax { .. })
  ));
}
