use std::fmt::Write as _;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use hmac::{Hmac, Mac};
use sha2::{Digest, Sha256};

use super::client_config::AwsCredentials;
use crate::utils::text::join_with;

type HmacSha256 = Hmac<Sha256>;

/// Headers `SigV4` never signs (`ALWAYS_UNSIGNABLE_HEADERS`).
const ALWAYS_UNSIGNABLE_HEADERS: [&str; 15] = [
  "authorization",
  "cache-control",
  "connection",
  "expect",
  "from",
  "keep-alive",
  "max-forwards",
  "pragma",
  "referer",
  "te",
  "trailer",
  "transfer-encoding",
  "upgrade",
  "user-agent",
  "x-amzn-trace-id",
];

/// Headers the signer regenerates (`GENERATED_HEADERS`).
const GENERATED_HEADERS: [&str; 3] = ["authorization", "x-amz-date", "date"];

/// One request to sign. Header names keep the caller's case; the list has JS
/// object semantics (insertion order, exact-key replacement).
pub(crate) struct SignableRequest<'a> {
  pub(crate) method: &'a str,
  /// The request path, already URI-encoded once (as sent on the wire).
  pub(crate) path: &'a str,
  pub(crate) headers: &'a mut Vec<(String, String)>,
  pub(crate) body: &'a [u8],
}

/// Signing scope and identity.
pub(crate) struct SigningScope<'a> {
  pub(crate) credentials: &'a AwsCredentials,
  pub(crate) region: &'a str,
  pub(crate) service: &'a str,
  /// The (clock-skew corrected) signing time.
  pub(crate) now: SystemTime,
}

/// Set or replace a header with JS object semantics (exact key).
pub(crate) fn set_header(headers: &mut Vec<(String, String)>, name: &str, value: String) {
  if let Some(entry) = headers.iter_mut().find(|(key, _)| key == name) {
    entry.1 = value;
  } else {
    headers.push((name.to_owned(), value));
  }
}

fn has_header(headers: &[(String, String)], name: &str) -> bool {
  headers
    .iter()
    .any(|(key, _)| key.eq_ignore_ascii_case(name))
}

pub(crate) fn sha256_hex(bytes: &[u8]) -> String {
  hex::encode(Sha256::digest(bytes))
}

fn hmac_sha256(key: &[u8], data: &[u8]) -> Vec<u8> {
  // HMAC accepts keys of any length, so construction cannot fail.
  let mut mac = HmacSha256::new_from_slice(key).unwrap_or_else(|_| unreachable!());
  mac.update(data);
  mac.finalize().into_bytes().to_vec()
}

/// Civil UTC date-time of a Unix timestamp (Howard Hinnant's algorithm):
/// `(year, month, day, hour, minute, second)`.
pub(crate) fn civil_from_unix(secs: u64) -> (i64, u32, u32, u32, u32, u32) {
  let days = i64::try_from(secs / 86_400).unwrap_or(i64::MAX);
  let secs_of_day = secs % 86_400;
  let (year, month, day) = eukhe_types::calendar::civil_from_days(days);
  let hour = u32::try_from(secs_of_day / 3600).unwrap_or(0);
  let minute = u32::try_from((secs_of_day % 3600) / 60).unwrap_or(0);
  let second = u32::try_from(secs_of_day % 60).unwrap_or(0);
  (year, month, day, hour, minute, second)
}

/// `(longDate, shortDate)`: `20250101T000000Z` and `20250101`.
fn format_dates(now: SystemTime) -> (String, String) {
  let secs = now
    .duration_since(UNIX_EPOCH)
    .unwrap_or(Duration::ZERO)
    .as_secs();
  let (year, month, day, hour, minute, second) = civil_from_unix(secs);
  (
    format!("{year:04}{month:02}{day:02}T{hour:02}{minute:02}{second:02}Z"),
    format!("{year:04}{month:02}{day:02}"),
  )
}

/// JS `encodeURIComponent(value).replace(/[!'()*]/g, hexEncode)`: every byte
/// outside `A-Z a-z 0-9 - _ . ~` percent-encoded (uppercase hex).
pub(crate) fn escape_uri(value: &str) -> String {
  let mut encoded = String::with_capacity(value.len());
  for byte in value.bytes() {
    if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
      encoded.push(char::from(byte));
    } else {
      let _ = write!(encoded, "%{byte:02X}");
    }
  }
  encoded
}

/// `getCanonicalPath` with `uriEscapePath`: dot segments normalized, then the
/// path encoded a second time with `/` kept.
fn canonical_path(path: &str) -> String {
  let mut segments: Vec<&str> = Vec::new();
  for segment in path.split('/') {
    if segment == ".." {
      segments.pop();
    } else if !matches!(segment, "" | ".") {
      segments.push(segment);
    }
  }
  let leading = if path.starts_with('/') { "/" } else { "" };
  let trailing = if !segments.is_empty() && path.ends_with('/') {
    "/"
  } else {
    ""
  };
  let normalized = format!("{leading}{}{trailing}", segments.join("/"));
  escape_uri(&normalized).replace("%2F", "/")
}

/// The canonical header map: lowercase names (later duplicates win, like
/// assigning into a JS object), trimmed values with whitespace runs
/// collapsed, sorted by name.
fn canonical_headers(headers: &[(String, String)]) -> Vec<(String, String)> {
  let mut canonical: Vec<(String, String)> = Vec::new();
  for (name, value) in headers {
    let lower = name.to_ascii_lowercase();
    if ALWAYS_UNSIGNABLE_HEADERS.contains(&lower.as_str())
      || lower.starts_with("proxy-")
      || lower.starts_with("sec-")
    {
      continue;
    }
    let value = value.split_whitespace().collect::<Vec<_>>().join(" ");
    set_header(&mut canonical, &lower, value);
  }
  canonical.sort_by(|left, right| left.0.cmp(&right.0));
  canonical
}

/// Sign `request` in place: adds `x-amz-security-token` (session
/// credentials), `x-amz-date`, `x-amz-content-sha256` (when applied), and
/// `authorization`.
pub(crate) fn sign_request(request: &mut SignableRequest<'_>, scope: &SigningScope<'_>) {
  request
    .headers
    .retain(|(name, _)| !GENERATED_HEADERS.contains(&name.to_ascii_lowercase().as_str()));
  let (long_date, short_date) = format_dates(scope.now);
  if let Some(token) = &scope.credentials.session_token {
    set_header(request.headers, "x-amz-security-token", token.clone());
  }
  set_header(request.headers, "x-amz-date", long_date.clone());

  let payload_hash = request
    .headers
    .iter()
    .find(|(name, _)| name.eq_ignore_ascii_case("x-amz-content-sha256"))
    .map_or_else(|| sha256_hex(request.body), |(_, value)| value.clone());
  // The SDK signer's `applyChecksum` (on for Bedrock and STS).
  if !has_header(request.headers, "x-amz-content-sha256") {
    set_header(
      request.headers,
      "x-amz-content-sha256",
      payload_hash.clone(),
    );
  }

  let canonical = canonical_headers(request.headers);
  let signed_headers = canonical
    .iter()
    .map(|(name, _)| name.as_str())
    .collect::<Vec<_>>()
    .join(";");
  let header_lines = join_with(
    "\n",
    canonical
      .iter()
      .map(|(name, value)| format!("{name}:{value}")),
  );
  let canonical_request = format!(
    "{}\n{}\n\n{header_lines}\n\n{signed_headers}\n{payload_hash}",
    request.method,
    canonical_path(request.path),
  );
  let credential_scope = format!(
    "{short_date}/{}/{}/aws4_request",
    scope.region, scope.service
  );
  let string_to_sign = format!(
    "AWS4-HMAC-SHA256\n{long_date}\n{credential_scope}\n{}",
    sha256_hex(canonical_request.as_bytes())
  );
  let date_key = hmac_sha256(
    format!("AWS4{}", scope.credentials.secret_access_key).as_bytes(),
    short_date.as_bytes(),
  );
  let region_key = hmac_sha256(&date_key, scope.region.as_bytes());
  let service_key = hmac_sha256(&region_key, scope.service.as_bytes());
  let signing_key = hmac_sha256(&service_key, b"aws4_request");
  let signature = hex::encode(hmac_sha256(&signing_key, string_to_sign.as_bytes()));
  set_header(
        request.headers,
        "authorization",
        format!(
            "AWS4-HMAC-SHA256 Credential={}/{credential_scope}, SignedHeaders={signed_headers}, Signature={signature}",
            scope.credentials.access_key_id
        ),
    );
}

#[cfg(test)]
#[path = "sigv4_tests.rs"]
mod tests;
