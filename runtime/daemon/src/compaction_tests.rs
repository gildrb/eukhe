use super::*;
use crate::durable_test_support::{answer, ask, hosted, kinds, Fixture};
use crate::protocol::result_response;
use serde_json::json;

fn manager(slot: &SessionSlot) -> (CompactionManager, Arc<EventPump>) {
  let pump = Arc::new(EventPump::new());
  let core = Arc::new(Mutex::new(SessionCore::test_core("/tmp".to_string())));
  (
    CompactionManager::new(slot.clone(), Arc::clone(&pump), core),
    pump,
  )
}

fn session_events(
  receiver: &mut tokio::sync::broadcast::Receiver<Arc<crate::worker::OutboundFrame>>,
) -> Vec<Value> {
  let mut events = Vec::new();
  while let Ok(frame) = receiver.try_recv() {
    let payload: Value = serde_json::from_slice(&frame.payload).expect("frame json");
    events.push(payload["event"].clone());
  }
  events
}

/// A session with nothing before the keep window answers the TS skip
/// message and announces the start/warning-end pair itself (no task
/// ran, so the bridge has nothing to translate).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_skipped_compaction_fails_with_its_frame_pair() {
  let fixture = Fixture::new();
  let slot = SessionSlot::default();
  slot.replace(hosted(&fixture).await);
  let (manager, pump) = manager(&slot);
  let mut receiver = pump.subscribe();

  let admission = RunAdmission::enter(&manager.core).await;
  let result = manager.run(Some("focus".to_string()), &admission).await;
  let response = result_response(None, "compact", result);
  assert!(!response.success);
  assert_eq!(
    response.error.as_deref(),
    Some(durable::TOO_SHORT_TO_COMPACT)
  );
  assert_eq!(
    session_events(&mut receiver),
    [
      json!({ "type": "compaction_start", "reason": "manual", "customInstructions": "focus" }),
      json!({
          "type": "compaction_end", "reason": "manual", "aborted": false,
          "willRetry": false, "errorMessage": durable::TOO_SHORT_TO_COMPACT,
          "errorSeverity": "warning", "customInstructions": "focus",
      }),
    ]
  );
  close(&slot).await;
}

/// A compaction over a long enough transcript answers the TS
/// `CompactionResult` and places the summary entry.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn compact_answers_the_compaction_result() {
  let fixture = Fixture::new();
  fixture.settings(&json!({ "compaction": { "keepRecentTokens": 1 } }));
  let slot = SessionSlot::default();
  let session = hosted(&fixture).await;
  slot.replace(Arc::clone(&session));
  let main = session.main().expect("main");
  ask(&fixture, &main, "first", "one").await;
  ask(&fixture, &main, "second", "two").await;
  fixture.faux.append_responses(vec![answer("SUMMARY")]);
  let (manager, _pump) = manager(&slot);

  let admission = RunAdmission::enter(&manager.core).await;
  let response = result_response(None, "compact", manager.run(None, &admission).await);
  assert!(response.success, "{response:?}");
  let data = response.data.expect("result");
  assert_eq!(data["summary"], json!("SUMMARY"));
  assert!(data["tokensBefore"]
    .as_u64()
    .is_some_and(|tokens| tokens > 0));
  assert!(kinds(&main)
    .await
    .iter()
    .any(|kind| kind == "pi.compaction"));
  close(&slot).await;
}

/// `abort_compaction` always succeeds: with no live run, and before the
/// session exists.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn abort_without_a_live_compaction_succeeds() {
  let slot = SessionSlot::default();
  let (manager, _pump) = manager(&slot);
  assert!(result_response(None, "abort_compaction", manager.abort().await).success);

  let fixture = Fixture::new();
  slot.replace(hosted(&fixture).await);
  assert!(result_response(None, "abort_compaction", manager.abort().await).success);
  close(&slot).await;
}

async fn close(slot: &SessionSlot) {
  if let Some(session) = slot.take() {
    session.close(cx()).await.expect("close");
  }
}
