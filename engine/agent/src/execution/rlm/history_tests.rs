use super::*;

#[test]
fn view_lines_become_values() {
  assert_eq!(
    lines("0+4|user: m0 user: m1\n4+1|eukhe: hi | there\n").unwrap(),
    vec![
      json!({ "id": 0, "n": 4, "text": "user: m0 user: m1" }),
      json!({ "id": 4, "n": 1, "text": "eukhe: hi | there" }),
    ]
  );
  assert_eq!(
    line("x|y").unwrap_err().to_string(),
    "the chat memory gave a line that is not id+n|text: \"x|y\""
  );
}
