use super::*;

#[test]
fn builtin_patterns_compile() {
  for regexp in [
    &DATE,
    &DURATION,
    &EMAIL,
    &IDN_EMAIL,
    &IPV4,
    &IPV6,
    &IRI_IPV_FUTURE_MATCH,
    &IRI_INVALID_IRI_CHARS,
    &IRI_REFERENCE_INVALID_IRI_CHARS,
    &IRI_REFERENCE_MALFORMED_SCHEME,
    &JSON_POINTER,
    &JSON_POINTER_URI_FRAGMENT,
    &RELATIVE_JSON_POINTER,
    &TIME,
    &URI_SCHEME,
    &URI_REFERENCE,
    &URI_TEMPLATE,
    &UUID,
  ] {
    let _ = regexp.test("");
  }
}

#[test]
fn formats_follow_typebox() {
  let cases: [(&str, &str, bool); 24] = [
    ("date", "2020-02-29", true),
    ("date", "2021-02-29", false),
    ("date-time", "2020-12-12T20:20:40+00:00", true),
    ("date-time", "2020-12-12t20:20:40z", true),
    ("date-time", "2020-12-12T20:20:40", false),
    ("time", "23:59:60Z", true),
    ("time", "22:59:60Z", false),
    ("time", "23:59:60+01:00", false),
    ("time", "22:59:60-01:00", true),
    ("duration", "P1Y2M", true),
    ("email", "a@b.co", true),
    ("email", "a@", false),
    ("ipv4", "192.168.0.1", true),
    ("ipv6", "::1", true),
    ("uuid", "123e4567-e89b-12d3-a456-426614174000", true),
    ("uri", "https://example.com/a?b#c", true),
    ("uri", "relative/path", false),
    ("uri-reference", "relative/path", true),
    ("url", "https://example.com", true),
    ("url", "not a url", false),
    ("regex", "(a", false),
    ("json-pointer", "/a~1b", true),
    ("iri", "http://[vF.addr]/x", true),
    ("unknown-format", "anything", true),
  ];
  for (format, value, expected) in cases {
    assert_eq!(test(format, value), expected, "{format} {value}");
  }
}
