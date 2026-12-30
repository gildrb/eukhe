use super::*;

#[test]
fn worker_frames_roundtrip() {
  rt::<DaemonWorkerFrameHeader>(
    r#"{"kind":"outbound","requestId":"r","outboundType":"session_event","activeSessionId":"s","payloadEncoding":"jsonl","snapshotPurpose":"attach"}"#,
  );
  rt::<DaemonWorkerCommand>(
    r#"{"type":"worker_auth","token":"t","supervisorGeneration":"g","supervisorPid":1,"supervisorSocketPath":"/s"}"#,
  );
  rt::<DaemonWorkerDescriptor>(
    r#"{"version":2,"workerId":"w","pid":9,"socketPath":"/w.sock","recoveryJournalPath":"/j","supervisorSocketPath":"/s","authenticationToken":"t","rootActiveSessionId":"a","createdAt":"c","updatedAt":"u","lifecycle":"ready","createCommand":{"sessionPath":"/p"},"consecutiveFailures":0}"#,
  );
  rt::<DaemonPeerCommand>(
    r#"{"type":"peer_auth","grantId":"g","token":"t","workerInstanceId":"w","purpose":"session_client"}"#,
  );
  rt::<DaemonWorkerCommand>(r#"{"type":"cancel_request","requestId":"r-1"}"#);
  assert_eq!(
    serde_json::to_value(WorkerLiveness::Recovering).expect("serialize"),
    serde_json::json!("recovering")
  );
}
