use super::{parse_new_args, NewSessionRequest};

fn request(name: Option<&str>, prompt: Option<&str>) -> Option<NewSessionRequest> {
  Some(NewSessionRequest {
    name: name.map(str::to_string),
    prompt: prompt.map(str::to_string),
  })
}

#[test]
fn new_takes_a_name_and_a_prompt() {
  assert_eq!(parse_new_args(""), request(None, None));
  assert_eq!(
    parse_new_args(r#"--name "second" -- gamma prompt"#),
    request(Some("second"), Some("gamma prompt"))
  );
  assert_eq!(
    parse_new_args(r#"--name "session name" --"#),
    request(Some("session name"), None)
  );
  assert_eq!(parse_new_args("--name solo"), request(Some("solo"), None));
  assert_eq!(
    parse_new_args("--name 'a b' --   x  y "),
    request(Some("a b"), Some("x  y"))
  );
  assert_eq!(
    parse_new_args("gamma prompt"),
    request(None, Some("gamma prompt"))
  );
  assert_eq!(
    parse_new_args("--names are words"),
    request(None, Some("--names are words"))
  );
}

#[test]
fn a_malformed_name_group_is_refused() {
  assert_eq!(parse_new_args("--name"), None);
  assert_eq!(parse_new_args(r#"--name "" -- x"#), None);
  assert_eq!(parse_new_args(r#"--name "open -- x"#), None);
  assert_eq!(parse_new_args(r#"--name "a" gamma"#), None);
  assert_eq!(parse_new_args(r#"--name "a" --gamma"#), None);
}
