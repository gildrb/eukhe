use super::*;

/// The TS #2381 parser table: marker+JSON, noise-prefixed marker,
/// no marker, non-JSON payload, and the empty dict all land where the
/// host-side report decides notice vs silence.
#[test]
fn parse_unavailable_python_skills_table() {
  let cases: Vec<(String, Option<UnavailablePythonSkills>)> = vec![
    (
      format!(
        "{PYTHON_SKILL_IMPORT_ERROR_REPORT_MARKER}{{\"lookup\":\"No module named 'lookup'\"}}\n"
      ),
      Some(vec![("lookup".into(), "No module named 'lookup'".into())]),
    ),
    (
      format!("noise\n{PYTHON_SKILL_IMPORT_ERROR_REPORT_MARKER}{{\"edit\":\"boom\"}}"),
      Some(vec![("edit".into(), "boom".into())]),
    ),
    ("some unrelated kernel output".to_string(), None),
    (
      format!("{PYTHON_SKILL_IMPORT_ERROR_REPORT_MARKER}not json"),
      None,
    ),
    (
      format!("{PYTHON_SKILL_IMPORT_ERROR_REPORT_MARKER}{{}}"),
      None,
    ),
  ];
  for (stdout, expected) in cases {
    assert_eq!(
      parse_unavailable_python_skills(&stdout),
      expected,
      "{stdout}"
    );
  }
}

#[test]
fn parse_unavailable_python_skills_drops_non_string_and_empty_values() {
  // Non-string values and empty messages drop (TS keeps only
  // non-empty string entries); ordering follows the marker's JSON.
  let stdout = format!(
            "{PYTHON_SKILL_IMPORT_ERROR_REPORT_MARKER}{{\"edit\":\"boom\",\"null_skill\":null,\"list_skill\":[1],\"empty_skill\":\"\",\"lookup\":\"No module named 'lookup'\"}}"
        );
  assert_eq!(
    parse_unavailable_python_skills(&stdout),
    Some(vec![
      ("edit".into(), "boom".into()),
      ("lookup".into(), "No module named 'lookup'".into()),
    ])
  );
  // A report whose every value drops stays silent.
  let stdout = format!("{PYTHON_SKILL_IMPORT_ERROR_REPORT_MARKER}{{\"empty_skill\":\"\"}}");
  assert_eq!(parse_unavailable_python_skills(&stdout), None);
}
