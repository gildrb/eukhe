use super::*;

/// The `/export` path argument parses exactly like the TS helper:
/// missing, bare, quoted, and whitespace-terminated arguments.
#[test]
fn path_arguments_parse() {
  assert_eq!(path_command_argument("/export", "/export"), None);
  assert_eq!(
    path_command_argument("/export out.html", "/export"),
    Some("out.html".to_string())
  );
  assert_eq!(
    path_command_argument("/export   out.html  ", "/export"),
    Some("out.html".to_string())
  );
  assert_eq!(
    path_command_argument("/export \"my file.html\"", "/export"),
    Some("my file.html".to_string())
  );
  assert_eq!(
    path_command_argument("/export 'my file.jsonl' extra", "/export"),
    Some("my file.jsonl".to_string())
  );
  assert_eq!(
    path_command_argument("/export a b c", "/export"),
    Some("a".to_string())
  );
  // An unclosed quote is no argument at all (TS returns undefined).
  assert_eq!(path_command_argument("/export \"unclosed", "/export"), None);
}
