use super::DaemonServerCapability;

#[test]
fn server_capability_round_trips_known_and_unknown_words() {
  let known = DaemonServerCapability::parse("idle_shutdown");
  assert_eq!(known, DaemonServerCapability::IdleShutdown);
  assert_eq!(
    serde_json::to_string(&known).expect("serialize"),
    "\"idle_shutdown\""
  );
  let unknown = DaemonServerCapability::parse("next_capability");
  assert_eq!(
    unknown,
    DaemonServerCapability::Other("next_capability".to_owned())
  );
  assert_eq!(
    serde_json::to_string(&unknown).expect("serialize"),
    "\"next_capability\""
  );
}
