use super::*;

fn chord(text: &str) -> Chord {
  text.parse().unwrap_or_else(|error| panic!("{error}"))
}

#[test]
fn a_chord_holds_its_modifiers_around_the_key_and_releases_in_reverse() {
  let presses = chord_presses(chord("cmd+shift+s")).unwrap_or_default();
  let steps: Vec<(u16, Edge, u64)> = presses
    .iter()
    .map(|press| (press.code, press.edge, press.flags))
    .collect();
  assert_eq!(
    steps,
    [
      (56, Edge::Down, 0x2_0000),
      (55, Edge::Down, 0x12_0000),
      (1, Edge::Down, 0x12_0000),
      (1, Edge::Up, 0x12_0000),
      (55, Edge::Up, 0x2_0000),
      (56, Edge::Up, 0),
    ]
  );
  assert_eq!(presses[2].text, Some('s'));
}

#[test]
fn named_keys_and_function_keys_have_their_codes() {
  let code = |text: &str| chord_presses(chord(text)).map(|presses| presses[0].code);
  assert_eq!(code("enter"), Ok(36));
  assert_eq!(code("f1"), Ok(122));
  assert_eq!(code("f20"), Ok(90));
  assert_eq!(chord_presses(chord("f24")), Err(NoKey));
}

#[test]
fn a_character_no_ansi_key_types_rides_on_key_zero() {
  let presses = chord_presses(chord("é")).unwrap_or_default();
  assert_eq!((presses[0].code, presses[0].text), (0, Some('é')));
}

#[test]
fn text_types_each_character_and_breaks_lines_with_return() {
  let presses = text_presses("a\r\nb\t");
  let downs: Vec<(u16, Option<char>)> = presses
    .iter()
    .filter(|press| press.edge == Edge::Down)
    .map(|press| (press.code, press.text))
    .collect();
  assert_eq!(
    downs,
    [(0, Some('a')), (RETURN, None), (0, Some('b')), (TAB, None)]
  );
  assert_eq!(presses.len(), 8);
}
