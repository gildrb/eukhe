use super::*;
use atspi::{Interface, State};
use zbus::Message;

#[test]
fn null_children_are_absent_but_invalid_destinations_fail_the_read() -> Result<()> {
  let path = ObjectPath::try_from("/org/a11y/atspi/accessible/42")?;
  let null = ObjectPath::try_from("/org/a11y/atspi/null")?;
  let reply = Message::method_call("/", "Children").build(&vec![(":1.2", &path), ("", &null)])?;
  let objects: Vec<Object> = reply.body().deserialize()?;
  let handles: Vec<_> = objects.into_iter().filter_map(|object| object.0).collect();
  assert_eq!(handles.len(), 1);
  assert_eq!(handles[0].bus.as_str(), ":1.2");
  assert_eq!(handles[0].path, path);

  let invalid = Message::method_call("/", "Children").build(&vec![("", &path)])?;
  assert!(invalid.body().deserialize::<Vec<Object>>().is_err());
  Ok(())
}

#[test]
fn accessible_replies_preserve_roles_high_state_bits_and_editability() -> Result<()> {
  let reply = Message::method_call("/", "Accessible").build(&(
    Role::PasswordText as u32,
    vec![0_u32, 1 << 10],
    vec!["org.a11y.atspi.EditableText"],
  ))?;
  let (role, states, interfaces): (NativeRole, States, Interfaces) = reply.body().deserialize()?;
  assert_eq!(role.0, Role::PasswordText);
  assert!(states.0.contains(State::HasPopup));
  assert!(interfaces.0.contains(Interface::EditableText));
  Ok(())
}
