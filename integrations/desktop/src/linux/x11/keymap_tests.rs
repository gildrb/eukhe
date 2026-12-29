use super::*;

/// Keycodes 8.. of a US layout fragment: `a A`, `1 !`, `Shift_L`,
/// `Control_L`, `Return`, then a free keycode.
fn us() -> Keymap {
  Keymap::new(
    8,
    2,
    vec![
      0x61, 0x41, //
      0x31, 0x21, //
      0xffe1, 0, //
      0xffe3, 0, //
      0xff0d, 0, //
      0, 0,
    ],
  )
}

#[test]
fn text_takes_shift_for_the_second_column_and_borrows_for_the_rest() {
  let plan = plan_text(&us(), "aA!\n€").unwrap_or_default();
  assert_eq!(
    plan,
    vec![
      Stroke::Mapped {
        modifiers: vec![],
        key: Some(Keycode(8))
      },
      Stroke::Mapped {
        modifiers: vec![Keycode(10)],
        key: Some(Keycode(8))
      },
      Stroke::Mapped {
        modifiers: vec![Keycode(10)],
        key: Some(Keycode(9))
      },
      Stroke::Mapped {
        modifiers: vec![],
        key: Some(Keycode(12))
      },
      Stroke::Borrowed {
        keysym: Keysym(0x0100_20ac)
      },
    ]
  );
  assert_eq!(us().spare(), Some(Keycode(13)));
}

#[test]
fn a_chord_presses_its_modifiers_and_adds_shift_for_a_shifted_key() {
  let chord = |text: &str| text.parse::<Chord>().map(|chord| plan_chord(&us(), chord));
  assert_eq!(
    chord("ctrl+a"),
    Ok(Ok(Stroke::Mapped {
      modifiers: vec![Keycode(11)],
      key: Some(Keycode(8))
    }))
  );
  assert_eq!(
    chord("ctrl+!"),
    Ok(Ok(Stroke::Mapped {
      modifiers: vec![Keycode(11), Keycode(10)],
      key: Some(Keycode(9))
    }))
  );
  assert_eq!(chord("alt+a"), Ok(Err(PlanError::Unmapped(0xffe9))));
}

#[test]
fn keysyms_follow_the_latin1_and_unicode_ranges() {
  assert_eq!(Keysym::of_char('é'), Keysym(0xe9));
  assert_eq!(Keysym::of_char('ł'), Keysym(0x0100_0142));
  assert_eq!(Keysym::of_char('\t'), Keysym(0xff09));
}
