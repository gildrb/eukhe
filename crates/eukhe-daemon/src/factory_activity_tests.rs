use super::*;

/// The opt-in default: no settings file, no factory lane.
#[test]
fn the_factory_lane_stays_unadvertised_until_enabled() {
  let dir = tempfile::TempDir::new().expect("temp dir");
  let agent_dir = dir.path().join("agent");
  std::fs::create_dir_all(&agent_dir).expect("agent dir");

  let disabled = advertised_server_capabilities(&agent_dir);
  assert!(
    !disabled.contains(&DaemonServerCapability::FactoryActivity),
    "the default factory gate stays off: {disabled:?}"
  );

  // `/factory on` persists `factory.enabled` in the settings file —
  // the exact shared key the lane advertisement reads.
  let settings = serde_json::json!({ "factory": { "enabled": true } });
  std::fs::write(
    agent_dir.join("settings.json"),
    serde_json::to_string(&settings).expect("serialize"),
  )
  .expect("write settings");
  let enabled = advertised_server_capabilities(&agent_dir);
  assert!(
    enabled.contains(&DaemonServerCapability::FactoryActivity),
    "the enabled factory advertises its lane: {enabled:?}"
  );

  // `/factory off` re-reads as disabled: the lane leaves the
  // advertisement again.
  let off = serde_json::json!({ "factory": { "enabled": false } });
  std::fs::write(
    agent_dir.join("settings.json"),
    serde_json::to_string(&off).expect("serialize"),
  )
  .expect("write settings");
  let disabled_again = advertised_server_capabilities(&agent_dir);
  assert!(
    !disabled_again.contains(&DaemonServerCapability::FactoryActivity),
    "the disabled factory lane leaves the advertisement: {disabled_again:?}"
  );
}

/// The lane validates the request, then answers the definitive
/// refusal while the session's kernel never booted (no python call
/// boots it during the test; a booted kernel answers its own factory
/// gate).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn factory_activity_validates_and_never_boots_a_kernel() {
  let (_dir, worker) =
    crate::durable_test_support::created_worker("factory-session", serde_json::json!(["ack"]))
      .await;
  let session = serde_json::json!({ "activeSessionId": "factory-session" });
  let missing = worker.dispatch("factory_activity", &session).await;
  assert_eq!(missing.error.as_deref(), Some("action is required"));
  let unknown = worker
    .dispatch(
      "factory_activity",
      &serde_json::json!({ "activeSessionId": "factory-session", "action": "nope" }),
    )
    .await;
  assert_eq!(
    unknown.error.as_deref(),
    Some("unknown factory activity action")
  );
  let graph = worker
    .dispatch(
      "factory_activity",
      &serde_json::json!({ "activeSessionId": "factory-session", "action": "graph" }),
    )
    .await;
  assert_eq!(graph.error.as_deref(), Some("Kernel is not running"));
}
