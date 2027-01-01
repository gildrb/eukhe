use super::*;

#[test]
fn unknown_color_keys_are_rejected_and_missing_themes_warn_before_fallback() {
  let file = ThemeFile {
    name: "x",
    vars: Vec::new(),
    colors: vec![("zz", None, Json::Num("3"))],
    export: [None, None, None],
  };
  assert_eq!(load(&file), Parsed::Rejected(Fault::Unknown("zz".into())));
  assert_eq!(
    resolve("dusk", &[]),
    Resolution {
      theme: Pick::Builtin(0),
      warned: true,
      cause: Some(Cause::NotFound),
      clashes: Vec::new(),
      broken: Vec::new(),
      outcomes: Vec::new(),
    }
  );
}
