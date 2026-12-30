use crate::{RawTheme, RawValue, Token};

#[test]
fn decode_indexes_vars_by_sorted_key_order() {
  let theme = RawTheme::decode(
    r#"{"name":"test","vars":{"z":"red","a":"blue"},"colors":{"accent":"z","border":"missing"}}"#,
  )
  .expect("valid theme JSON");

  assert_eq!(
    theme,
    RawTheme {
      name: "test".into(),
      vars: vec![
        (
          "a".into(),
          RawValue::Str {
            text: "blue".into(),
            var: None,
          },
        ),
        (
          "z".into(),
          RawValue::Str {
            text: "red".into(),
            var: None,
          },
        ),
      ],
      colors: vec![
        (
          "accent".into(),
          Some(Token::Accent),
          RawValue::Str {
            text: "z".into(),
            var: Some(1),
          },
        ),
        (
          "border".into(),
          Some(Token::Border),
          RawValue::Str {
            text: "missing".into(),
            var: None,
          },
        ),
      ],
      export: [None, None, None],
    }
  );
}
