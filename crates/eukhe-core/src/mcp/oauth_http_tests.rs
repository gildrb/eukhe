use super::*;

#[test]
fn response_header_lookup_is_case_insensitive() {
  let response = OAuthHttpResponse {
    status: 200,
    headers: vec![(
      "content-type".to_string(),
      "Application/JSON; charset=utf-8".to_string(),
    )],
    body: String::new(),
  };
  assert_eq!(
    response.header("Content-Type"),
    Some("Application/JSON; charset=utf-8")
  );
  assert_eq!(
    response.content_type(),
    Some("application/json".to_string())
  );
  assert_eq!(response.header("missing"), None);
}
