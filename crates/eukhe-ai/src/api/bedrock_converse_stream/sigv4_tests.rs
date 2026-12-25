use super::*;

/// A request captured from the TS SDK (`@aws-sdk/client-bedrock-runtime`
/// 3.1127) against a local server, with its signature.
#[test]
fn matches_the_sdk_signature() {
  let mut headers: Vec<(String, String)> = [
            ("content-type", "application/json"),
            ("content-length", "131"),
            ("x-amz-user-agent", "aws-sdk-js/3.1126.0"),
            ("user-agent", "aws-sdk-js/3.1126.0 ua/2.1 os/linux#6.18.50 lang/js md/nodejs#26.10.0 api/bedrock-runtime#3.1126.0 m/N,E,e"),
            ("host", "127.0.0.1:40851"),
            ("x-custom", "v"),
            ("amz-sdk-invocation-id", "3cddd098-db3c-485f-a034-681e429db393"),
            ("amz-sdk-request", "attempt=1; max=3"),
        ]
        .into_iter()
        .map(|(name, value)| (name.to_owned(), value.to_owned()))
        .collect();
  let body = br#"{"messages":[{"role":"user","content":[{"text":"hello"},{"cachePoint":{"type":"default"}}]}],"inferenceConfig":{"maxTokens":64000}}"#;
  let credentials = AwsCredentials {
    access_key_id: "AKIDEXAMPLE".into(),
    secret_access_key: "secret".into(),
    session_token: Some("sess".into()),
  };
  // 20261006T203527Z
  let now = UNIX_EPOCH + Duration::from_secs(1_791_318_927);
  sign_request(
    &mut SignableRequest {
      method: "POST",
      path: "/model/us.anthropic.claude-sonnet-4-5-20250929-v1%3A0/converse-stream",
      headers: &mut headers,
      body,
    },
    &SigningScope {
      credentials: &credentials,
      region: "us-west-2",
      service: "bedrock",
      now,
    },
  );
  let get = |name: &str| {
    headers
      .iter()
      .find(|(key, _)| key == name)
      .map(|(_, value)| value.as_str())
  };
  assert_eq!(get("x-amz-date"), Some("20261006T203527Z"));
  assert_eq!(get("x-amz-security-token"), Some("sess"));
  assert_eq!(
    get("x-amz-content-sha256"),
    Some("0176c117e24fc8abd9f897f648056fbcd506c34e126ea648fd0d7c9cd319d780")
  );
  assert_eq!(
            get("authorization"),
            Some("AWS4-HMAC-SHA256 Credential=AKIDEXAMPLE/20261006/us-west-2/bedrock/aws4_request, SignedHeaders=amz-sdk-invocation-id;amz-sdk-request;content-length;content-type;host;x-amz-content-sha256;x-amz-date;x-amz-security-token;x-amz-user-agent;x-custom, Signature=addad7cb00964361c2b954cf2cea1f5dce660a166eadccbaeb3d8f427617d023")
        );
}

#[test]
fn double_encodes_the_canonical_path() {
  assert_eq!(
    canonical_path("/model/a%3Ab/converse-stream"),
    "/model/a%253Ab/converse-stream"
  );
  assert_eq!(canonical_path("/a/./b/../c/"), "/a/c/");
}
