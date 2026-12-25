use super::*;

/// The redaction step through the core: `$1` expands to the captured
/// name, and every fit is replaced.
#[test]
fn replace_all_expands_captures() {
  let text = "api_token = \"abc\" x secret_key='d'";
  assert_eq!(
    PreviewShape::SecretQuoted.replace_all(text, "$1=<redacted>"),
    "api_token=<redacted> x secret_key=<redacted>"
  );
}

/// Spans from the core count chars; the slices land on the right bytes
/// after multi-byte chars.
#[test]
fn spans_land_after_multibyte_chars() {
  assert_eq!(
    PreviewShape::ChainSeparator.split("é && ü; x"),
    vec!["é", "ü", "x"]
  );
}
