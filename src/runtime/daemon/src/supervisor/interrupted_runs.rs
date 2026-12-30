use std::collections::HashMap;

use eukhe_bend::rules::restart_turn::{self, GaveUp, Prior};
use eukhe_types::daemon::{DaemonOutbound, SessionEvent};
use serde_json::{json, Value};

use crate::supervisor::registry::canonical_session_file_string;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum InterruptedRun {
  Unresponsive { after_ms: u64 },
  CrashLoop { failures: u32 },
}

impl InterruptedRun {
  fn cause(self) -> String {
    match self {
      Self::Unresponsive { after_ms } => format!(
        "The session worker stopped responding for {}s",
        after_ms / 1_000
      ),
      Self::CrashLoop { failures } => {
        format!("The session worker crashed {failures} times in a row")
      }
    }
  }

  fn given_up(self) -> String {
    format!(
      "{}; Eukhe stopped restarting it and ended the run.",
      self.cause()
    )
  }
}

impl super::Supervisor {
  pub(super) fn end_followed_turn(&self, active_session_id: &str, run: InterruptedRun) {
    let row = eukhe_types::session::AgentMessage::Custom(eukhe_types::session::CustomMessage {
      custom_type: eukhe_types::custom_type::WORKER_RESTART_NOTICE_CUSTOM_TYPE.to_string(),
      content: eukhe_types::ai::UserContent::Text(run.given_up()),
      display: true,
      details: None,
      timestamp: crate::util::now_ms(),
      rest: serde_json::Map::default(),
    });
    for event in [
      SessionEvent::MessageStart {
        message: row.clone(),
        assistant_message_event: None,
      },
      SessionEvent::MessageEnd { message: row },
      SessionEvent::TurnEnd {
        answer: None,
        error: Some(run.given_up()),
      },
      SessionEvent::AgentEnd {
        messages: Vec::new(),
      },
    ] {
      let outbound = DaemonOutbound::SessionEvent {
        active_session_id: active_session_id.to_string(),
        event,
        meta: None,
        rest: serde_json::Map::default(),
      };
      match serde_json::to_vec(&outbound) {
        Ok(line) => {
          self.publish_session_line(active_session_id, &super::subscribers::event_line(line));
        }
        Err(error) => self.log_line(&format!(
          "the turn end of given-up session {active_session_id} did not serialize: {error}"
        )),
      }
    }
  }
}

#[derive(Debug, Clone, PartialEq)]
struct Declared {
  cause: String,
  declared_at: String,
}

#[derive(Debug, Clone, PartialEq)]
enum Record {
  Pending(Declared),
  Ended { worker_id: String },
}

#[derive(Debug, Default)]
pub(crate) struct InterruptedRuns {
  records: std::sync::Mutex<HashMap<String, Record>>,
}

impl InterruptedRuns {
  fn records(&self) -> std::sync::MutexGuard<'_, HashMap<String, Record>> {
    self
      .records
      .lock()
      .unwrap_or_else(std::sync::PoisonError::into_inner)
  }

  pub(crate) fn declare(&self, session_file: &str, run: InterruptedRun) {
    let declared = Declared {
      cause: run.cause(),
      declared_at: format!("{}#{}", crate::util::now_iso(), uuid::Uuid::new_v4()),
    };
    self.records().insert(
      canonical_session_file_string(session_file),
      Record::Pending(declared),
    );
  }

  pub(crate) fn give_up(&self, session_file: &str, run: InterruptedRun) -> GaveUp {
    let key = canonical_session_file_string(session_file);
    let prior = match self.records().get(&key) {
      None => Prior::Clear,
      Some(Record::Pending(_)) => Prior::Unsettled,
      Some(Record::Ended { .. }) => Prior::Ended,
    };
    let next = restart_turn::gave_up(prior);
    self.declare(session_file, run);
    next
  }

  pub(crate) fn payload_for(&self, session_file: &str) -> Option<Value> {
    match self
      .records()
      .get(&canonical_session_file_string(session_file))
    {
      Some(Record::Pending(declared)) => Some(json!({
          "cause": declared.cause,
          "declaredAt": declared.declared_at,
      })),
      Some(Record::Ended { .. }) | None => None,
    }
  }

  pub(crate) fn launched(&self, session_file: &str) {
    let key = canonical_session_file_string(session_file);
    let mut records = self.records();
    if matches!(records.get(&key), Some(Record::Ended { .. })) {
      records.remove(&key);
    }
  }

  pub(crate) fn settle(
    &self,
    session_file: &str,
    worker_id: &str,
    payload: &Value,
    create_data: Option<&Value>,
  ) {
    let flag = |key: &str| {
      create_data
        .and_then(|data| data.get(key))
        .and_then(Value::as_bool)
        .unwrap_or(false)
    };
    if !flag("interruptedRunPersisted") {
      return;
    }
    let declared_at = payload.get("declaredAt").and_then(Value::as_str);
    let key = canonical_session_file_string(session_file);
    let mut records = self.records();
    let settled = matches!(
        records.get(&key),
        Some(Record::Pending(declared)) if Some(declared.declared_at.as_str()) == declared_at
    );
    if !settled {
      return;
    }
    if flag("interruptedRunEnded") {
      records.insert(
        key,
        Record::Ended {
          worker_id: worker_id.to_string(),
        },
      );
    } else {
      records.remove(&key);
    }
  }

  pub(crate) fn run_started(&self, worker_id: &str) {
    self.records().retain(
      |_, record| !matches!(record, Record::Ended { worker_id: ended } if ended == worker_id),
    );
  }
}

#[cfg(test)]
#[path = "interrupted_runs_tests.rs"]
mod tests;
