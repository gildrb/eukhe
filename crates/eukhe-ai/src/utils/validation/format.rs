use unicode_normalization::UnicodeNormalization;

use super::idna;
use super::regexp::{static_regexp, JsRegExp};
use crate::utils::js::utf16_len;

static_regexp!(DATE, r"^\d{4}-\d\d-\d\d$", "");
static_regexp!(
  DURATION,
  r"^P((\d+Y(\d+M(\d+D)?)?|\d+M(\d+D)?|\d+D)(T(\d+H(\d+M(\d+S)?)?|\d+M(\d+S)?|\d+S))?|T(\d+H(\d+M(\d+S)?)?|\d+M(\d+S)?|\d+S)|\d+W)$",
  ""
);
static_regexp!(
  EMAIL,
  r#"^(?:[a-z0-9!#$%&'*+/=?^_`{|}~-]+(?:\.[a-z0-9!#$%&'*+/=?^_`{|}~-]+)*|"(?:[^"\\]|\\[\x20-\x7e])*")@(?:[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?(?:\.[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?)*|\[(?:IPv6:[a-f0-9:]+|(?:25[0-5]|2[0-4][0-9]|1[0-9]{2}|[1-9]?[0-9])(?:\.(?:25[0-5]|2[0-4][0-9]|1[0-9]{2}|[1-9]?[0-9])){3})\])$"#,
  "i"
);
static_regexp!(
  IDN_EMAIL,
  r#"^(?:[A-Za-z0-9!#$%&'*+\/=?^_`{|}~\u{0080}-\u{10FFFF}-]+(?:\.[A-Za-z0-9!#$%&'*+\/=?^_`{|}~\u{0080}-\u{10FFFF}-]+)*|"(?:[^"\\]|\\.)*")@[\p{L}\p{N}](?:[\p{L}\p{N}-]{0,62})(?<!-)(?:\.[\p{L}\p{N}](?:[\p{L}\p{N}-]{0,62})(?<!-))*$"#,
  "iu"
);
const IPV4_ADDRESS: &str =
  r"(?:(?:25[0-5]|2[0-4]\d|1\d\d|[1-9]?\d)\.){3}(?:25[0-5]|2[0-4]\d|1\d\d|[1-9]?\d)";
static_regexp!(IPV4, &format!("^{IPV4_ADDRESS}$"), "");

// Six groups (possibly compressed), then two groups or an IPv4 address.
// The remaining forms compress all but one or zero trailing groups.
const IPV6_PREFIX: &str = r"(?:(?:[0-9a-f]{1,4}:){6}|::(?:[0-9a-f]{1,4}:){5}|(?:[0-9a-f]{1,4})?::(?:[0-9a-f]{1,4}:){4}|(?:(?:[0-9a-f]{1,4}:)?[0-9a-f]{1,4})?::(?:[0-9a-f]{1,4}:){3}|(?:(?:[0-9a-f]{1,4}:){0,2}[0-9a-f]{1,4})?::(?:[0-9a-f]{1,4}:){2}|(?:(?:[0-9a-f]{1,4}:){0,3}[0-9a-f]{1,4})?::[0-9a-f]{1,4}:|(?:(?:[0-9a-f]{1,4}:){0,4}[0-9a-f]{1,4})?::)";
const IPV6_TAIL: &str = r"(?:(?:[0-9a-f]{1,4}:){0,5}[0-9a-f]{1,4})?::[0-9a-f]{1,4}|(?:(?:[0-9a-f]{1,4}:){0,6}[0-9a-f]{1,4})?::";
const IPV6_PAIR: &str = r"[0-9a-f]{1,4}:[0-9a-f]{1,4}";
fn ipv6_address() -> String {
  format!("(?:{IPV6_PREFIX}(?:{IPV6_PAIR}|{IPV4_ADDRESS})|{IPV6_TAIL})")
}
static_regexp!(IPV6, &format!("^{}$", ipv6_address()), "i");
static_regexp!(IRI_IPV_FUTURE_MATCH, r"\[[vV][0-9a-fA-F]+\.[^\]]+\]", "");
static_regexp!(
  IRI_INVALID_IRI_CHARS,
  r"[\x00-\x20<>\^`{|}\\]|%(?![0-9a-fA-F]{2})",
  ""
);
static_regexp!(
  IRI_REFERENCE_INVALID_IRI_CHARS,
  r"[\x00-\x20\x7F\\]|%(?![0-9a-fA-F]{2})",
  ""
);
static_regexp!(
  IRI_REFERENCE_MALFORMED_SCHEME,
  r"^[a-zA-Z][a-zA-Z0-9+\-.]*\/\/",
  ""
);
static_regexp!(JSON_POINTER, r"^(?:\/(?:[^~/]|~0|~1)*)*$", "");
static_regexp!(
  JSON_POINTER_URI_FRAGMENT,
  r"^#(?:\/(?:[a-z0-9_\-.!$&'()*+,;:=@]|%[0-9a-f]{2}|~0|~1)*)*$",
  "i"
);
static_regexp!(
  RELATIVE_JSON_POINTER,
  r"^(?:0|[1-9][0-9]*)(?:#|(?:\/(?:[^~/]|~0|~1)*)*)$",
  ""
);
const HOUR_MINUTE: &str = r"(?:[01]\d|2[0-3]):[0-5]\d";
static_regexp!(
  TIME,
  &format!(r"^{HOUR_MINUTE}:(?:[0-5]\d|60)(?:\.\d+)?(?:[Zz]|[+-]{HOUR_MINUTE})$"),
  ""
);

// Only a scheme may introduce a colon in the first path segment. A leading
// `//` requires an authority, where a registered name also covers IPv4.
const SCHEME: &str = r"[a-z][a-z0-9+\-.]*:";
const USER_INFO: &str = r"(?:[-a-z0-9._~!$&'()*+,;=:]|%[0-9a-f]{2})*";
const REGISTERED_NAME: &str = r"(?:[-a-z0-9._~!$&'()*+,;=]|%[0-9a-f]{2})*";
const IPV_FUTURE: &str = r"v[0-9a-f]+\.[-a-z0-9._~!$&'()*+,;=:]+";
const PATH: &str = r"(?:[-a-z0-9._~!$&'()*+,;=:@/]|%[0-9a-f]{2})*";
const QUERY_OR_FRAGMENT: &str = r"(?:[-a-z0-9._~!$&'()*+,;=:@/?]|%[0-9a-f]{2})*";
static_regexp!(URI_SCHEME, &format!("^{SCHEME}"), "i");
static_regexp!(
  URI_REFERENCE,
  &format!(
    r"^(?:{SCHEME}|(?![^/?#]*:))(?://(?:{USER_INFO}@)?(?:\[(?:{}|{IPV_FUTURE})\]|{REGISTERED_NAME})(?::\d*)?(?=[/?#]|$)|(?!//)){PATH}(?:\?{QUERY_OR_FRAGMENT})?(?:#{QUERY_OR_FRAGMENT})?$",
    ipv6_address()
  ),
  "i"
);
static_regexp!(
  URI_TEMPLATE,
  r#"^(?:(?:[^\x00-\x20"<>%\\^`{|}\x7f]|%[0-9a-f]{2})|\{[+#./;?&=,!@|]?(?:[a-z0-9_]|%[0-9a-f]{2})+(?:\.(?:[a-z0-9_]|%[0-9a-f]{2})+)*(?::[1-9]\d{0,3}|\*)?(?:,(?:[a-z0-9_]|%[0-9a-f]{2})+(?:\.(?:[a-z0-9_]|%[0-9a-f]{2})+)*(?::[1-9]\d{0,3}|\*)?)*\})*$"#,
  "i"
);
static_regexp!(UUID, r"^[0-9a-f]{8}-(?:[0-9a-f]{4}-){3}[0-9a-f]{12}$", "i");

/// One validator per format name; unregistered formats pass.
type FormatCheck = fn(&str) -> bool;

const FORMATS: &[(&str, FormatCheck)] = &[
  ("date-time", |value| {
    value
      .split_once(['T', 't'])
      .is_some_and(|(date, time)| is_date(date) && is_time(time))
  }),
  ("date", is_date),
  ("duration", |value| DURATION.test(value)),
  ("email", |value| EMAIL.test(value)),
  ("hostname", idna::is_hostname),
  ("idn-email", |value| {
    IDN_EMAIL.test(&value.nfc().collect::<String>())
  }),
  ("idn-hostname", idna::is_idn_hostname),
  ("ipv4", |value| IPV4.test(value)),
  ("ipv6", |value| IPV6.test(value)),
  ("iri-reference", |value| {
    !IRI_REFERENCE_INVALID_IRI_CHARS.test(value)
      && !IRI_REFERENCE_MALFORMED_SCHEME.test(value)
      && url::Url::parse("http://example.com")
        .and_then(|base| base.join(value))
        .is_ok()
  }),
  ("iri", is_iri),
  ("json-pointer-uri-fragment", |value| {
    JSON_POINTER_URI_FRAGMENT.test(value)
  }),
  ("json-pointer", |value| JSON_POINTER.test(value)),
  ("regex", |value| JsRegExp::unicode(value).is_ok()),
  ("relative-json-pointer", |value| {
    RELATIVE_JSON_POINTER.test(value)
  }),
  ("time", is_time),
  ("uri-reference", |value| URI_REFERENCE.test(value)),
  ("uri-template", |value| URI_TEMPLATE.test(value)),
  ("uri", |value| {
    URI_SCHEME.test(value) && URI_REFERENCE.test(value)
  }),
  ("url", |value| url::Url::parse(value).is_ok()),
  ("uuid", |value| UUID.test(value)),
];

/// `Format.Test(format, value)`: unregistered formats pass.
pub(crate) fn test(format: &str, value: &str) -> bool {
  FORMATS
    .iter()
    .find_map(|(name, check)| (*name == format).then_some(*check))
    .is_none_or(|check| check(value))
}

/// Both grammars check ASCII digits and field widths before conversion.
fn digits(group: &str) -> u32 {
  group
    .bytes()
    .fold(0, |value, digit| value * 10 + u32::from(digit - b'0'))
}

fn is_date(value: &str) -> bool {
  if !DATE.test(value) {
    return false;
  }
  eukhe_types::calendar::valid_date(
    i64::from(digits(&value[..4])),
    digits(&value[5..7]),
    digits(&value[8..]),
  )
}

/// `IsTime(value, strictTimeZone = true)`.
fn is_time(value: &str) -> bool {
  if !TIME.test(value) {
    return false;
  }
  if &value[6..8] != "60" {
    return true;
  }
  let minutes = |text: &str| digits(&text[..2]) * 60 + digits(&text[3..5]);
  let offset = value.find(['+', '-']).map_or(0, |sign| {
    let magnitude = i64::from(minutes(&value[sign + 1..]));
    if value.as_bytes()[sign] == b'-' {
      -magnitude
    } else {
      magnitude
    }
  });
  (i64::from(minutes(value)) - offset).rem_euclid(1440) == 1439
}

const IPV_FUTURE_MATCH_MAX_LENGTH: usize = 2048;

fn is_iri(value: &str) -> bool {
  if IRI_INVALID_IRI_CHARS.test(value) {
    return false;
  }
  let candidate = IRI_IPV_FUTURE_MATCH
    .find_range(value)
    .filter(|_| utf16_len(value) < IPV_FUTURE_MATCH_MAX_LENGTH)
    .map(|range| format!("{}[::1]{}", &value[..range.start], &value[range.end..]));
  url::Url::parse(candidate.as_deref().unwrap_or(value)).is_ok()
}

#[cfg(test)]
#[path = "format_tests.rs"]
mod tests;
