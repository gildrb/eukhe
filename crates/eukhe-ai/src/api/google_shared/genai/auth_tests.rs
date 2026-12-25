use super::*;

#[test]
fn api_key_header_is_added_once() {
  let auth = NodeAuth::new(Some("key".to_owned()), None);
  let mut headers = vec![("content-type".to_owned(), "application/json".to_owned())];
  let runtime = tokio::runtime::Builder::new_current_thread()
    .build()
    .unwrap();
  runtime
    .block_on(auth.add_auth_headers(&mut headers, "https://x", None))
    .unwrap();
  runtime
    .block_on(auth.add_auth_headers(&mut headers, "https://x", None))
    .unwrap();
  assert_eq!(
    headers,
    vec![
      ("content-type".to_owned(), "application/json".to_owned()),
      ("x-goog-api-key".to_owned(), "key".to_owned()),
    ]
  );
}

#[test]
fn ephemeral_tokens_are_rejected() {
  let auth = NodeAuth::new(Some("auth_tokens/abc".to_owned()), None);
  let mut headers = Vec::new();
  let runtime = tokio::runtime::Builder::new_current_thread()
    .build()
    .unwrap();
  let error = runtime
    .block_on(auth.add_auth_headers(&mut headers, "https://x", None))
    .unwrap_err();
  assert_eq!(
    error.to_string(),
    "Ephemeral tokens are only supported by the live API."
  );
}

#[test]
fn missing_key_file_reports_enoent() {
  let runtime = tokio::runtime::Builder::new_current_thread()
    .build()
    .unwrap();
  let options = GoogleAuthOptions {
    key_filename: "/nonexistent/eukhe-google-key.json".to_owned(),
  };
  let error = runtime
    .block_on(get_client(Some(&options), None))
    .unwrap_err();
  assert_eq!(
    error.to_string(),
    "ENOENT: no such file or directory, open '/nonexistent/eukhe-google-key.json'"
  );
}

#[test]
fn credential_files_require_their_fields() {
  let runtime = tokio::runtime::Builder::new_current_thread()
    .build()
    .unwrap();
  let error = runtime
    .block_on(credential_from_json(
      &json!({ "type": "authorized_user" }),
      None,
    ))
    .unwrap_err();
  assert_eq!(
    error.to_string(),
    "The incoming JSON object does not contain a client_id field"
  );
  let error = runtime
    .block_on(credential_from_json(
      &json!({ "type": "service_account" }),
      None,
    ))
    .unwrap_err();
  assert_eq!(
    error.to_string(),
    "The incoming JSON object does not contain a client_email field"
  );
}

#[test]
fn quota_project_becomes_user_project_header() {
  let credential = AccessCredential {
    access_token: "token".to_owned(),
    quota_project_id: Some("billing".to_owned()),
  };
  assert_eq!(
    credential.request_headers(),
    vec![
      ("authorization".to_owned(), "Bearer token".to_owned()),
      ("x-goog-user-project".to_owned(), "billing".to_owned()),
    ]
  );
}
