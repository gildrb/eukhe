use super::*;

const REFUSAL: &str = r#"400 {"type":"error","error":{"type":"invalid_request_error","message":"Claude Code 2.1.280 does not support this model; version 2.1.300 or newer is required.","details":{"error_code":"claude_code_version_too_old"}}}"#;

#[test]
fn a_refusal_naming_a_newer_version_retries_with_it() {
  assert_eq!(
    refusal(REFUSAL, "2.1.280"),
    Refusal::Retry {
      required: "2.1.300".to_owned()
    }
  );
}

#[test]
fn a_refusal_of_the_named_version_or_without_one_is_final() {
  assert_eq!(
    refusal(REFUSAL, "2.1.300"),
    Refusal::Final {
      required: Some("2.1.300".to_owned())
    }
  );
  assert_eq!(
    refusal(
      r#"400 {"details":{"error_code":"claude_code_version_too_old"}}"#,
      "2.1.321"
    ),
    Refusal::Final { required: None }
  );
}

#[test]
fn other_errors_are_not_refusals() {
  assert_eq!(
    refusal(r#"400 {"error":{"message":"stop"}}"#, "2.1.321"),
    Refusal::Other
  );
}

#[test]
fn versions_compare_by_number() {
  assert!(semver("2.1.1000") > semver("2.1.321"));
  assert_eq!(semver("2.1"), None);
  assert_eq!(semver("v2.1.3"), None);
}

#[test]
fn a_learned_version_only_moves_forward_and_clones_share_it() {
  let version = ClientVersion::default();
  let shared = version.clone();
  version.learn("9.0.0");
  shared.learn("3.0.0");
  assert_eq!(shared.current(), "9.0.0");
}
