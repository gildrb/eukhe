use super::*;
use serde_json::Map;

fn grant_context() -> GrantContext {
  GrantContext {
    worker_instance_id: "inst-1".to_string(),
    active_session_id: "abc123".to_string(),
    session_created: true,
  }
}

fn grant(expires_at: &str) -> DaemonWorkerPeerGrant {
  DaemonWorkerPeerGrant {
    grant_id: "g1".to_string(),
    token: "secret".to_string(),
    expires_at: expires_at.to_string(),
    purpose: "session_client".to_string(),
    worker_instance_id: "inst-1".to_string(),
    active_session_id: "abc123".to_string(),
    issuer_generation: "sup:1".to_string(),
  }
}

fn peer_auth(token: &str) -> DaemonPeerCommand {
  DaemonPeerCommand::PeerAuth {
    id: None,
    grant_id: "g1".to_string(),
    token: token.to_string(),
    worker_instance_id: "inst-1".to_string(),
    purpose: "session_client".to_string(),
    rest: Map::default(),
  }
}

fn soon(now_ms: u64, delta_ms: i64) -> String {
  crate::util::iso_from_unix_ms(((now_ms as i64) + delta_ms) as u64)
}

const NOW: u64 = 1_000_000;

#[test]
fn grant_issue_burn_single_use() {
  let store = PeerGrantStore::new();
  let context = grant_context();
  store
    .register(grant(&soon(NOW, 10_000)), &context, "sup:1", NOW)
    .expect("register");
  let admitted = store
    .authenticate(&peer_auth("secret"), &context, NOW)
    .expect("auth");
  assert_eq!(admitted.active_session_id, "abc123");
  // Single use: the second presentation of the same grant fails.
  let replay = store.authenticate(&peer_auth("secret"), &context, NOW);
  assert_eq!(replay.unwrap_err(), PEER_AUTH_FAILED);
}

#[test]
fn grant_burns_even_on_wrong_token() {
  let store = PeerGrantStore::new();
  let context = grant_context();
  store
    .register(grant(&soon(NOW, 10_000)), &context, "sup:1", NOW)
    .expect("register");
  assert_eq!(
    store
      .authenticate(&peer_auth("wrong"), &context, NOW)
      .unwrap_err(),
    PEER_AUTH_FAILED
  );
  // Burned by the failed attempt: the correct token no longer works.
  assert_eq!(
    store
      .authenticate(&peer_auth("secret"), &context, NOW)
      .unwrap_err(),
    PEER_AUTH_FAILED
  );
}

#[test]
fn grant_expires() {
  let store = PeerGrantStore::new();
  let context = grant_context();
  store
    .register(grant(&soon(NOW, 10_000)), &context, "sup:1", NOW)
    .expect("register");
  // Past the TTL window: the grant is expired.
  let later = NOW + 10_001;
  assert_eq!(
    store
      .authenticate(&peer_auth("secret"), &context, later)
      .unwrap_err(),
    PEER_AUTH_FAILED
  );
}

#[test]
fn grant_registration_rejects_bad_shape() {
  let store = PeerGrantStore::new();
  let context = grant_context();
  // Expired at registration time.
  let mut expired = grant(&soon(NOW, 10_000));
  expired.expires_at = soon(NOW, -1);
  assert_eq!(
    store.register(expired, &context, "sup:1", NOW).unwrap_err(),
    PEER_GRANT_INVALID
  );
  // TTL over the limit (31s out).
  assert_eq!(
    store
      .register(grant(&soon(NOW, 31_000)), &context, "sup:1", NOW)
      .unwrap_err(),
    PEER_GRANT_INVALID
  );
  // Wrong purpose.
  let mut purpose = grant(&soon(NOW, 10_000));
  purpose.purpose = "supervisor".to_string();
  assert_eq!(
    store.register(purpose, &context, "sup:1", NOW).unwrap_err(),
    PEER_GRANT_INVALID
  );
  // Wrong worker instance.
  let mut instance = grant(&soon(NOW, 10_000));
  instance.worker_instance_id = "inst-2".to_string();
  assert_eq!(
    store
      .register(instance, &context, "sup:1", NOW)
      .unwrap_err(),
    PEER_GRANT_INVALID
  );
  // Unknown session.
  let mut session = grant(&soon(NOW, 10_000));
  session.active_session_id = "other".to_string();
  assert_eq!(
    store.register(session, &context, "sup:1", NOW).unwrap_err(),
    PEER_GRANT_INVALID
  );
  // Not yet created session.
  let mut uncreated = grant_context();
  uncreated.session_created = false;
  assert_eq!(
    store
      .register(grant(&soon(NOW, 10_000)), &uncreated, "sup:1", NOW)
      .unwrap_err(),
    PEER_GRANT_INVALID
  );
  // Issued by a different supervisor generation.
  assert_eq!(
    store
      .register(grant(&soon(NOW, 10_000)), &context, "sup:2", NOW)
      .unwrap_err(),
    PEER_GRANT_INVALID
  );
  // A fresh grant is still accepted after the rejects.
  store
    .register(grant(&soon(NOW, 10_000)), &context, "sup:1", NOW)
    .expect("register");
}

#[test]
fn grant_cap_sweeps_expired() {
  let store = PeerGrantStore::new();
  let context = grant_context();
  for index in 0..PEER_GRANT_LIMIT {
    let mut one = grant(&soon(NOW, 10_000));
    one.grant_id = format!("live-{index}");
    store
      .register(one, &context, "sup:1", NOW)
      .expect("register within cap");
  }
  let mut over = grant(&soon(NOW, 10_000));
  over.grant_id = "over-cap".to_string();
  assert_eq!(
    store.register(over, &context, "sup:1", NOW).unwrap_err(),
    PEER_GRANT_INVALID
  );
  // Advance past the live grants' expiry: the registration sweep
  // frees the cap for fresh grants.
  let later = NOW + 10_001;
  let mut fresh = grant(&soon(later, 10_000));
  fresh.grant_id = "fresh".to_string();
  store
    .register(fresh, &context, "sup:1", later)
    .expect("swept the expired grants");
  // The swept grants are gone: presenting one no longer authenticates.
  let mut stale_auth = peer_auth("secret");
  let DaemonPeerCommand::PeerAuth {
    grant_id: stale_id, ..
  } = &mut stale_auth;
  *stale_id = "live-0".to_string();
  assert_eq!(
    store
      .authenticate(&stale_auth, &context, later)
      .unwrap_err(),
    PEER_AUTH_FAILED
  );
}

#[test]
fn peer_gate_requires_session_plane_and_matching_session() {
  let grant = grant(&soon(NOW, 10_000));
  let attach = serde_json::json!({ "activeSessionId": "abc123" });
  let wrong = serde_json::json!({ "activeSessionId": "other" });
  assert!(peer_command_allowed("attach", &attach, &grant));
  assert!(peer_command_allowed("prompt", &attach, &grant));
  // The abort-and-send interrupt rides the session plane too (TS
  // `abort_and_send_queued: "session"`).
  assert!(peer_command_allowed(
    "abort_and_send_queued",
    &attach,
    &grant
  ));
  assert!(!peer_command_allowed("prompt", &wrong, &grant));
  assert!(!peer_command_allowed(
    "attach",
    &serde_json::json!({}),
    &grant
  ));
  assert!(!peer_command_allowed("shutdown", &attach, &grant));
  assert!(!peer_command_allowed("create", &attach, &grant));
  assert!(!peer_command_allowed("rename", &attach, &grant));
  assert!(!peer_command_allowed(
    "worker_register_peer_transport",
    &attach,
    &grant
  ));
}

#[test]
fn worker_purpose_grants_burn_and_gate_to_delivery() {
  let store = PeerGrantStore::new();
  let context = grant_context();
  let mut grant = grant(&soon(NOW, 10_000));
  grant.purpose = "worker".to_string();
  store
    .register(grant.clone(), &context, "sup:1", NOW)
    .expect("worker grant registers");
  let mut presentation = peer_auth("secret");
  let DaemonPeerCommand::PeerAuth {
    purpose: auth_purpose,
    ..
  } = &mut presentation;
  *auth_purpose = "worker".to_string();
  let admitted = store
    .authenticate(&presentation, &context, NOW)
    .expect("worker grant authenticates");
  assert_eq!(admitted.purpose, "worker");
  // Single use, like the session-client grant.
  assert_eq!(
    store
      .authenticate(&presentation, &context, NOW)
      .unwrap_err(),
    PEER_AUTH_FAILED
  );
  // The peer-worker gate: only worker_deliver_message, only for the
  // grant's session.
  let delivery = serde_json::json!({ "targetActiveSessionId": "abc123" });
  let wrong = serde_json::json!({ "targetActiveSessionId": "other" });
  assert!(worker_peer_command_allowed(
    "worker_deliver_message",
    &delivery,
    &grant
  ));
  assert!(!worker_peer_command_allowed(
    "worker_deliver_message",
    &wrong,
    &grant
  ));
  assert!(!worker_peer_command_allowed("get_state", &delivery, &grant));
  assert!(!worker_peer_command_allowed("list", &delivery, &grant));
  assert!(!worker_peer_command_allowed("shutdown", &delivery, &grant));
  // Worker connections never stream session events.
  let role = ConnectionRole::PeerWorker {
    session: Arc::new(PeerSession::new(grant)),
  };
  assert!(!role.streams(OutboundType::SessionEvent));
}

#[test]
fn peer_session_attach_gates_event_stream() {
  let role = ConnectionRole::SessionClient {
    session: Arc::new(PeerSession::new(grant(&soon(NOW, 10_000)))),
  };
  let supervisor = ConnectionRole::Supervisor {
    generation: "sup:1".to_string(),
  };
  let streams = |role: &ConnectionRole| {
    [
      role.streams(OutboundType::SessionEvent),
      role.streams(OutboundType::StateTreeUpdate),
    ]
  };
  let not_attached = streams(&role);
  if let ConnectionRole::SessionClient { session } = &role {
    session.mark_attached();
  }
  let attached = streams(&role);
  if let ConnectionRole::SessionClient { session } = &role {
    session.mark_detached();
  }
  // A direct client never gets the state tree frames: only the
  // supervisor routes them, to the subscribed connections.
  assert_eq!(
    [
      not_attached,
      attached,
      streams(&role),
      streams(&ConnectionRole::Unauthenticated),
      streams(&supervisor),
    ],
    [
      [false, false],
      [true, false],
      [false, false],
      [false, false],
      [true, true],
    ]
  );
}
