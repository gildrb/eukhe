use super::*;
use serde_json::json;

#[test]
fn a_daemon_speaks_a_build_only_with_its_protocol_and_schema() {
  let identity = Identity::this();
  let wire = identity.wire();
  let hello =
    |version: u64, schema: &str| json!({"protocol": {"version": version}, "schemaId": schema});
  assert_eq!(
    [
      wire.speaks(&hello(DAEMON_PROTOCOL_VERSION, DAEMON_SCHEMA_ID)),
      wire.speaks(&hello(DAEMON_PROTOCOL_VERSION, "protocol-7-schema-0-x")),
      wire.speaks(&hello(DAEMON_PROTOCOL_VERSION + 1, DAEMON_SCHEMA_ID)),
      wire.speaks(&json!({})),
    ],
    [true, false, false, false]
  );
}
