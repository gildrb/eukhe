use std::sync::Arc;

use tokio::sync::Mutex;

use super::jsonrpc;
use super::meta::{
  eukhe_meta, EukheEventPhase, EukheOutcome, EukheSessionMeta, EUKHE_META_NAMESPACE,
};
use super::types::AcpSessionUpdate;
use serde_json::{json, Value};

pub type FrameSink = tokio::sync::mpsc::UnboundedSender<Value>;

pub struct UpdateProducer {
  session_id: String,
  sink: FrameSink,
  state: Mutex<ProducerState>,
}

#[derive(Debug, Default)]
struct ProducerState {
  event_sequence: u64,
  next_prompt_turn_id: u64,
  active_prompt_turn_id: u64,
  admission: AdmissionState,
}

#[derive(Debug, Default)]
struct AdmissionState {
  mode: AdmissionMode,
  held: Vec<Value>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum AdmissionMode {
  #[default]
  Buffering,
  Open,
  Closed,
}

impl UpdateProducer {
  pub fn new(session_id: impl Into<String>, sink: FrameSink) -> Arc<Self> {
    Arc::new(UpdateProducer {
      session_id: session_id.into(),
      sink,
      state: Mutex::new(ProducerState::default()),
    })
  }

  pub async fn begin_prompt(&self) -> u64 {
    let mut state = self.state.lock().await;
    state.next_prompt_turn_id += 1;
    state.active_prompt_turn_id = state.next_prompt_turn_id;
    state.active_prompt_turn_id
  }

  pub async fn active_prompt_turn(&self) -> u64 {
    self.state.lock().await.active_prompt_turn_id
  }

  pub async fn finish_prompt(&self, turn_id: u64) {
    let mut state = self.state.lock().await;
    if state.active_prompt_turn_id == turn_id {
      state.active_prompt_turn_id = 0;
    }
  }

  pub async fn commit_session_new_response(&self) {
    let mut state = self.state.lock().await;
    if state.admission.mode != AdmissionMode::Buffering {
      return;
    }
    state.admission.mode = AdmissionMode::Open;
    let held = std::mem::take(&mut state.admission.held);
    for frame in held {
      self.send(frame);
    }
  }

  pub async fn close(&self) {
    let mut state = self.state.lock().await;
    state.admission.mode = AdmissionMode::Closed;
    state.admission.held.clear();
  }

  pub async fn publish(
    &self,
    update: &AcpSessionUpdate,
    turn_id: u64,
    phase: EukheEventPhase,
    outcome: Option<EukheOutcome>,
  ) -> bool {
    let mut state = self.state.lock().await;
    state.event_sequence += 1;
    let frame = self.correlate(update, turn_id, phase, outcome, state.event_sequence);
    self.deliver(&mut state.admission, frame)
  }

  fn correlate(
    &self,
    update: &AcpSessionUpdate,
    turn_id: u64,
    phase: EukheEventPhase,
    outcome: Option<EukheOutcome>,
    event_sequence: u64,
  ) -> Value {
    let mut value = update.to_bare_value();
    let correlation = EukheSessionMeta {
      prompt_turn_id: Some(turn_id),
      event_sequence: Some(event_sequence),
      phase: Some(phase),
      outcome,
      ..Default::default()
    };
    let meta = value
      .as_object_mut()
      .expect("session updates are objects")
      .entry("_meta")
      .or_insert_with(|| eukhe_meta(&EukheSessionMeta::default()));
    let namespace = meta
      .as_object_mut()
      .expect("_meta is a namespaced object")
      .entry(EUKHE_META_NAMESPACE.to_string())
      .or_insert_with(|| json!({}));
    let mut payload =
      serde_json::from_value::<EukheSessionMeta>(namespace.clone()).unwrap_or_default();
    payload.prompt_turn_id = correlation.prompt_turn_id;
    payload.event_sequence = correlation.event_sequence;
    payload.phase = correlation.phase;
    payload.outcome = correlation.outcome;
    *namespace = serde_json::to_value(&payload).expect("meta payload serializes");
    jsonrpc::notification(
      update.method().name(),
      &json!({ "sessionId": self.session_id, "update": value }),
    )
  }

  fn deliver(&self, admission: &mut AdmissionState, frame: Value) -> bool {
    match admission.mode {
      AdmissionMode::Buffering => {
        admission.held.push(frame);
        true
      }
      AdmissionMode::Open => {
        self.send(frame);
        true
      }
      AdmissionMode::Closed => false,
    }
  }

  fn send(&self, frame: Value) {
    let _ = self.sink.send(frame);
  }
}
