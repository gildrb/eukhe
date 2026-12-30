use super::*;

#[test]
fn normalizes_diagnostic_values() {
  assert_eq!(
    normalize_diagnostic_value(Some("  id ")),
    Some("id".to_owned())
  );
  assert_eq!(normalize_diagnostic_value(Some("   ")), None);
  assert_eq!(normalize_diagnostic_value(Some(&"R".repeat(201))), None);
}
