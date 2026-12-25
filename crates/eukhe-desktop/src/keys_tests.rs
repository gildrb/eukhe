use super::*;

fn chord(modifiers: &[Modifier], key: Option<Key>) -> Chord {
  Chord {
    modifiers: modifiers
      .iter()
      .fold(Modifiers::NONE, |held, modifier| held.with(*modifier)),
    key,
  }
}

#[test]
fn every_alias_parses_to_its_key() {
  let cases: [(&[&str], Chord); 11] = [
    (
      &["cmd", "META", "super", "win", "windows", "command"],
      chord(&[Modifier::Meta], None),
    ),
    (&["option", "alt"], chord(&[Modifier::Alt], None)),
    (&["control", "Ctrl"], chord(&[Modifier::Ctrl], None)),
    (&["enter", "return"], chord(&[], Some(Key::Enter))),
    (&["esc", "Escape"], chord(&[], Some(Key::Escape))),
    (&["delete", "del"], chord(&[], Some(Key::Delete))),
    (&["up", "arrowup"], chord(&[], Some(Key::Up))),
    (&["down", "arrowdown"], chord(&[], Some(Key::Down))),
    (&["left", "arrowleft"], chord(&[], Some(Key::Left))),
    (&["right", "arrowright"], chord(&[], Some(Key::Right))),
    (
      &["printscreen", "printscr"],
      chord(&[], Some(Key::PrintScreen)),
    ),
  ];
  for (aliases, expected) in cases {
    for alias in aliases {
      assert_eq!(alias.parse::<Chord>(), Ok(expected), "{alias}");
    }
  }
}

#[test]
fn a_chord_holds_its_modifiers_around_one_key() {
  assert_eq!(
    "cmd + Shift+P".parse::<Chord>(),
    Ok(chord(
      &[Modifier::Meta, Modifier::Shift],
      Some(Key::Char('p'))
    ))
  );
  assert_eq!(
    "ctrl+f12".parse::<Chord>(),
    Ok(chord(
      &[Modifier::Ctrl],
      Some(Key::Function(FunctionKey(12)))
    ))
  );
  assert_eq!(
    "shift+meta+ctrl+é".parse::<Chord>().map(|c| c.to_string()),
    Ok("ctrl+shift+meta+é".to_owned())
  );
}

#[test]
fn malformed_chords_are_refused() {
  assert_eq!(
    "ctrl++".parse::<Chord>(),
    Err(KeyError::Empty {
      chord: "ctrl++".to_owned()
    })
  );
  assert_eq!(
    "garbage".parse::<Chord>(),
    Err(KeyError::Unknown {
      name: "garbage".to_owned()
    })
  );
  assert_eq!(
    "f25".parse::<Chord>(),
    Err(KeyError::Unknown {
      name: "f25".to_owned()
    })
  );
  assert_eq!(
    "cmd+command+s".parse::<Chord>(),
    Err(KeyError::DuplicateModifier {
      modifier: Modifier::Meta
    })
  );
  assert_eq!(
    "a+b".parse::<Chord>(),
    Err(KeyError::TwoKeys {
      first: "a".to_owned(),
      second: "b".to_owned()
    })
  );
}

#[test]
fn chords_decode_from_json_strings() {
  assert_eq!(
    serde_json::from_str::<Chord>("\"cmd+s\"").ok(),
    Some(chord(&[Modifier::Meta], Some(Key::Char('s'))))
  );
  assert!(serde_json::from_str::<Chord>("\"cmd+\"").is_err());
}
