use reqwest::header::HeaderValue;

use super::*;

#[test]
fn records_headers_like_fetch_entries() {
  let mut headers = HeaderMap::new();
  headers.append("x-b", HeaderValue::from_static("1"));
  headers.append("x-a", HeaderValue::from_static("2"));
  headers.append("x-b", HeaderValue::from_static("3"));
  headers.append("set-cookie", HeaderValue::from_static("a=1"));
  headers.append("set-cookie", HeaderValue::from_static("b=2"));
  let record = headers_to_record(&headers);
  let entries: Vec<(&str, &str)> = record
    .iter()
    .map(|(k, v)| (k.as_str(), v.as_str()))
    .collect();
  assert_eq!(
    entries,
    [("set-cookie", "b=2"), ("x-a", "2"), ("x-b", "1, 3")]
  );
}

#[test]
fn merges_provider_headers_case_insensitively() {
  let defaults: ProviderHeaders = [
    ("User-Agent".to_owned(), Some("pi".to_owned())),
    ("X-Default".to_owned(), Some("1".to_owned())),
  ]
  .into_iter()
  .collect();
  let overrides: ProviderHeaders = [
    ("user-agent".to_owned(), Some("custom".to_owned())),
    ("x-default".to_owned(), None),
  ]
  .into_iter()
  .collect();
  let merged = provider_headers_to_record(&[Some(&defaults), None, Some(&overrides)]).unwrap();
  assert_eq!(
    merged.into_iter().collect::<Vec<_>>(),
    [("user-agent".to_owned(), "custom".to_owned())]
  );
  assert_eq!(provider_headers_to_record(&[None]), None);
}
