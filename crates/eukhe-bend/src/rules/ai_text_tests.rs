use super::*;

#[test]
fn the_core_reads_versions_and_data_urls() {
  assert_eq!(
    [
      gemini_major("gemini-2.5-pro"),
      gemini_major("gemini-live-3x"),
      gemini_major("gemini-x")
    ],
    [Some("2".to_owned()), Some("3".to_owned()), None]
  );
  assert_eq!(
    [
      api_version("/v1beta/models"),
      api_version("/v1beta2"),
      api_version("/vbeta"),
      api_version("/v1x/")
    ],
    [true, true, false, false]
  );
  assert_eq!(
    data_url("data:image/png;base64,QUJD"),
    Some(("image/png", "QUJD"))
  );
  assert_eq!(data_url("data:é;base64,QQ"), Some(("é", "QQ")));
  assert_eq!(data_url("data:;base64,QQ"), None);
  assert_eq!(data_url("data:a;base64,Q\nQ"), None);
}

#[test]
fn the_core_splits_event_streams() {
  assert_eq!(event_boundary("é\n\r\nb"), Some(2..5));
  assert_eq!(event_boundary("a\r\n"), None);
  assert_eq!(event_boundary("a\r\n\r"), Some(1..4));
  assert_eq!(lines("a\r\nb\rc\n"), ["a", "b", "c", ""]);
  assert_eq!(lines(""), [""]);
}
