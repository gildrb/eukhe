use super::*;
use crate::preferences::theme::{ColorMode, Theme};

fn theme() -> Theme {
  Theme::builtin("forge", ColorMode::TrueColor)
}

fn scopes(code: &str) -> Vec<(String, Scope)> {
  tokenize(code)
}

fn line_text(line: &Line) -> String {
  line.iter().map(|s| s.content.as_str()).collect()
}

#[test]
fn print_call_scopes() {
  let toks = scopes("print('visual parity ok')");
  assert_eq!(
    toks,
    vec![
      ("print".into(), Scope::BuiltIn),
      ("(".into(), Scope::Plain),
      ("'visual parity ok'".into(), Scope::String),
      (")".into(), Scope::Plain),
    ]
  );
}

#[test]
fn fstring_is_one_token() {
  let toks = scopes("print(f'line {i}')");
  assert!(toks.contains(&("f'line {i}'".into(), Scope::String)));
}

#[test]
fn def_header_scopes() {
  let toks = scopes("def foo(x, y=1):");
  assert_eq!(
    toks,
    vec![
      ("def".into(), Scope::Keyword),
      (" ".into(), Scope::Plain),
      ("foo".into(), Scope::Title),
      ("(".into(), Scope::Plain),
      ("x, y=".into(), Scope::Params),
      ("1".into(), Scope::Number),
      (")".into(), Scope::Plain),
      (":".into(), Scope::Plain),
    ]
  );
}

#[test]
fn def_header_line_text_is_lossless() {
  // The params group's opening paren renders plain but must reach the
  // stream: dropping it loses text from the rendered line.
  let code = "def gutter_probe(count=7):";
  let lines = highlight_python(code, &SyntaxPalette::from_theme(&theme()));
  assert_eq!(lines.len(), 1);
  assert_eq!(line_text(&lines[0]), code);
}

#[test]
fn class_header_scopes() {
  let toks = scopes("class Foo(Bar):");
  assert_eq!(
    toks,
    vec![
      ("class".into(), Scope::Keyword),
      (" ".into(), Scope::Plain),
      ("Foo".into(), Scope::Title),
      ("(".into(), Scope::Plain),
      ("Bar".into(), Scope::Params),
      (")".into(), Scope::Plain),
      (":".into(), Scope::Plain),
    ]
  );
}

#[test]
fn keywords_literals_numbers() {
  let toks =
    scopes("for i in range(3):\n    raise ValueError('boom')\nx = None\ny = 0x1F + 1.5e3j");
  assert!(toks.contains(&("for".into(), Scope::Keyword)));
  assert!(toks.contains(&("in".into(), Scope::Keyword)));
  assert!(toks.contains(&("range".into(), Scope::BuiltIn)));
  assert!(toks.contains(&("3".into(), Scope::Number)));
  assert!(toks.contains(&("raise".into(), Scope::Keyword)));
  assert!(toks.contains(&("None".into(), Scope::Literal)));
  assert!(toks.contains(&("0x1F".into(), Scope::Number)));
  assert!(toks.contains(&("1.5e3j".into(), Scope::Number)));
  assert!(toks.contains(&("'boom'".into(), Scope::String)));
  // Plain identifiers keep the default color (ValueError is
  // user-defined, so no token carries it with a non-plain scope).
  assert!(toks
    .iter()
    .filter(|(t, _)| t.contains("ValueError"))
    .all(|(_, s)| *s == Scope::Plain));
}

#[test]
fn comment_scope() {
  let toks = scopes("# comment line\nx = 1");
  assert_eq!(toks[0], ("# comment line".into(), Scope::Comment));
  assert!(toks.contains(&("1".into(), Scope::Number)));
}

#[test]
fn triple_quoted_string_spans_lines() {
  let code = "s = '''a\nb'''\nt = 1";
  let toks = scopes(code);
  assert!(toks.contains(&("'''a\nb'''".into(), Scope::String)));
  let lines = highlight_python(code, &SyntaxPalette::from_theme(&theme()));
  assert_eq!(lines.len(), 3);
  assert_eq!(line_text(&lines[0]), "s = '''a");
  assert_eq!(line_text(&lines[1]), "b'''");
  assert_eq!(line_text(&lines[2]), "t = 1");
}

#[test]
fn plain_identifiers_stay_plain() {
  let toks = scopes("self.x = _hidden");
  assert!(toks.iter().all(|(_, scope)| *scope == Scope::Plain));
}

#[test]
fn escaped_quote_stays_in_string() {
  let toks = scopes("x = 'a\\'b'");
  assert!(toks.contains(&("'a\\'b'".into(), Scope::String)));
}
