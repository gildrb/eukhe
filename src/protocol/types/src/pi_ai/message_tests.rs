use super::DiagnosticKind;

#[test]
fn diagnostic_kind_round_trips_known_and_unknown_words() {
  let known = DiagnosticKind::parse("provider_stream_failure");
  assert_eq!(known, DiagnosticKind::ProviderStreamFailure);
  assert_eq!(
    serde_json::to_string(&known).expect("serialize"),
    "\"provider_stream_failure\""
  );
  let unknown = DiagnosticKind::parse("new_diagnostic");
  assert_eq!(unknown, DiagnosticKind::Other("new_diagnostic".to_owned()));
  assert_eq!(
    serde_json::to_string(&unknown).expect("serialize"),
    "\"new_diagnostic\""
  );
}
