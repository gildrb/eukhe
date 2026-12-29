use super::*;

/// The projection of a text, as the laws state it (model `proj`): the
/// line lengths and endings recounted from the bytes.
fn recount(content: &str) -> (bool, Vec<(usize, Option<LineEnding>)>) {
  let body = content.strip_prefix(BOM).unwrap_or(content);
  let bytes: Vec<char> = body.chars().collect();
  let mut lines = Vec::new();
  let mut len = 0;
  for (at, c) in bytes.iter().enumerate() {
    if *c == '\n' {
      let crlf = at > 0 && bytes[at - 1] == '\r';
      lines.push((
        len - usize::from(crlf),
        Some(if crlf {
          LineEnding::CrLf
        } else {
          LineEnding::Lf
        }),
      ));
      len = 0;
    } else {
      len += 1;
    }
  }
  lines.push((len, None));
  (content.starts_with(BOM), lines)
}

/// The scan is the projection the laws state, on texts of content, lone
/// `\r`, `\r\n`, `\n`, multi-byte chars and a BOM; the LF text joins its
/// lines with `\n`.
#[test]
fn the_scan_is_the_projection() {
  for text in [
    "",
    "\n",
    "a",
    "\u{FEFF}é\r\nb\r\n",
    "a\rb\r\nc\r\r\nd\n",
    "\r",
    "\r\n\r",
    "x\n\u{FEFF}y",
  ] {
    let projection = Projection::of(text);
    let lines: Vec<_> = projection
      .lines
      .iter()
      .map(|line| (line.text.chars().count(), line.end))
      .collect();
    assert_eq!((projection.bom, lines), recount(text), "{text:?}");
    assert_eq!(
      projection.lf_text(),
      text.strip_prefix(BOM).unwrap_or(text).replace("\r\n", "\n")
    );
  }
}

/// The carry and a write's decision reach the compiled core.
#[test]
fn carry_and_write_reach_the_core() {
  assert_eq!(carry(&Projection::of("a\r\nb\n")), LineEnding::CrLf);
  assert_eq!(
    kept(&Projection::of("\u{FEFF}a\r\nb"), &Projection::of("x\ny")),
    Kept {
      bom: true,
      sep: LineEnding::CrLf,
      warn: true
    }
  );
}
