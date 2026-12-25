use super::*;

#[test]
fn parses_imf_fixdates() {
  let ms = parse_http_date("Tue, 06 Oct 2026 20:25:28 GMT").expect("parses");
  assert_eq!(civil(ms), (2026, 10, 6, 20, 25, 28));
  assert_eq!(parse_http_date("garbage"), None);
  let mut skew = ClockSkew::default();
  let date = "Sun, 1 Jan 1970 00:00:-9223372036854775 GMT";
  assert!(skew.update(&[("date".to_owned(), date.to_owned())]));
  assert_eq!(skew.signing_time(), UNIX_EPOCH);
}

#[test]
fn sanitizes_error_codes_like_the_sdk() {
  assert_eq!(
    sanitize_error_code("ValidationException:http://internal.amazon.com/coral/"),
    "ValidationException"
  );
  assert_eq!(
    sanitize_error_code("com.amazon#ThrottlingException"),
    "ThrottlingException"
  );
}

#[test]
fn resolves_partition_dns_suffixes() {
  assert_eq!(partition_dns_suffixes("us-east-1").0, "amazonaws.com");
  assert_eq!(partition_dns_suffixes("cn-north-1").0, "amazonaws.com.cn");
  assert_eq!(partition_dns_suffixes("us-iso-east-1").0, "c2s.ic.gov");
  assert_eq!(partition_dns_suffixes("mars").0, "amazonaws.com");
}

#[test]
fn classifies_retryable_errors() {
  let mut throttled = SdkError::plain("ThrottlingException", "slow");
  throttled.service_exception = true;
  assert_eq!(retry_for(&throttled), Some(Retry::THROTTLING));
  let refused =
    SdkError::plain("Error", "connect ECONNREFUSED 127.0.0.1:1").with_code("ECONNREFUSED");
  assert_eq!(retry_for(&refused), Some(Retry::TRANSIENT));
  assert_eq!(retry_for(&request_aborted()), None);
}
