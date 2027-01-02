use super::*;

#[test]
fn daemon_rejection_text_cannot_impersonate_transport_failures() {
  for message in [
    "Timed out after running a tool",
    "Failed to connect to the provider",
    "Connection to the Eukhe daemon closed",
    "Unknown state operand: --bogus",
    "invalid cursor: x",
  ] {
    assert_eq!(json_error_reason(&anyhow::anyhow!(message)), "api_error");
  }
}
