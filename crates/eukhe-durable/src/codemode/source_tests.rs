use super::*;

fn error(message: &str) -> Result<CodemodeSource, CodemodeSourceError> {
  Err(CodemodeSourceError(message.to_owned()))
}

#[test]
fn plain_source_is_kept() {
  assert_eq!(
    parse_codemode_source("text(1);\nreturn 2;"),
    Ok(CodemodeSource {
      code: "text(1);\nreturn 2;".to_owned(),
      options: CodemodeSourceOptions::default(),
    })
  );
}

#[test]
fn options_line_is_split() {
  assert_eq!(
    parse_codemode_source(
      "  // @options: {\"max_output_tokens\": 2000, \"timeout_ms\": 30000}\r\nreturn 1;"
    ),
    Ok(CodemodeSource {
      code: "\nreturn 1;".to_owned(),
      options: CodemodeSourceOptions {
        max_output_tokens: Some(2000),
        timeout_ms: Some(30000),
      },
    })
  );
  assert_eq!(
    parse_codemode_source("// @options: {\"max_output_tokens\": 1.0, \"timeout_ms\": 1e3}\nx"),
    Ok(CodemodeSource {
      code: "\nx".to_owned(),
      options: CodemodeSourceOptions {
        max_output_tokens: Some(1),
        timeout_ms: Some(1000),
      },
    })
  );
}

#[test]
fn empty_input_fails() {
  assert_eq!(
            parse_codemode_source(" \n\t"),
            error("Expected JavaScript source text (non-empty). Provide JS only, optionally with a first line `// @options: {\"max_output_tokens\": 1000}`.")
        );
}

#[test]
fn misplaced_options_line_fails() {
  assert_eq!(
    parse_codemode_source("x;\ny;\n  // @options: {}"),
    error("The // @options: line must be the first line of the input; found one on line 3")
  );
}

#[test]
fn options_without_code_fail() {
  assert_eq!(
    parse_codemode_source("// @options: {}\n  \n"),
    error("The @options line must be followed by JavaScript source on subsequent lines")
  );
  assert_eq!(
    parse_codemode_source("// @options: {}"),
    error("The @options line must be followed by JavaScript source on subsequent lines")
  );
}

#[test]
fn invalid_options_fail() {
  let object =
    "@options must be a JSON object with supported fields `max_output_tokens` and `timeout_ms`";
  assert_eq!(parse_codemode_source("// @options:\nx"), error(object));
  assert_eq!(parse_codemode_source("// @options: [1]\nx"), error(object));
  assert_eq!(parse_codemode_source("// @options: null\nx"), error(object));
  assert_eq!(
    parse_codemode_source("// @options: {\"timeout_ms\": 1, \"b\": 2, \"7\": 3}\nx"),
    error("@options only supports `max_output_tokens` and `timeout_ms`; got `7`")
  );
  assert_eq!(
    parse_codemode_source("// @options: {\"b\": 2, \"c\": 3}\nx"),
    error("@options only supports `max_output_tokens` and `timeout_ms`; got `b`")
  );
  let tokens = "@options field `max_output_tokens` must be a non-negative safe integer";
  assert_eq!(
    parse_codemode_source("// @options: {\"max_output_tokens\": -1}\nx"),
    error(tokens)
  );
  assert_eq!(
    parse_codemode_source("// @options: {\"max_output_tokens\": 1.5}\nx"),
    error(tokens)
  );
  assert_eq!(
    parse_codemode_source("// @options: {\"max_output_tokens\": null}\nx"),
    error(tokens)
  );
  assert_eq!(
    parse_codemode_source("// @options: {\"max_output_tokens\": 9007199254740992}\nx"),
    error(tokens)
  );
  let timeout = "@options field `timeout_ms` must be a positive integer up to 2147483647";
  assert_eq!(
    parse_codemode_source("// @options: {\"timeout_ms\": 0}\nx"),
    error(timeout)
  );
  assert_eq!(
    parse_codemode_source("// @options: {\"timeout_ms\": 2147483648}\nx"),
    error(timeout)
  );
  assert_eq!(
    parse_codemode_source("// @options: {\"timeout_ms\": 2147483647}\nx")
      .map(|source| source.options),
    Ok(CodemodeSourceOptions {
      max_output_tokens: None,
      timeout_ms: Some(2_147_483_647)
    })
  );
}

#[test]
fn invalid_json_fails() {
  let Err(CodemodeSourceError(message)) = parse_codemode_source("// @options: {\nx") else {
    panic!("expected an error");
  };
  assert!(message.starts_with(
    "@options must be valid JSON with supported fields `max_output_tokens` and `timeout_ms`: "
  ));
}
