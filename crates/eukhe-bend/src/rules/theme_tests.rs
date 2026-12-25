use super::*;

/// The core is reached: a file whose key names no token is rejected
/// with that key; a name no file advertises is the default theme with
/// a warning; the shipped forge theme paints 59 colors.
#[test]
fn the_core_answers() {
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
  assert_eq!(shipped(0).len(), 59);
}
