use super::Client;
use serde_json::Value;
use std::collections::VecDeque;
use std::time::{Duration, Instant};

impl Client {
  #[allow(dead_code)] // Some protocol suites only select live frames.
  pub(super) fn read_response_and_lines(&mut self, id: &str) -> (Value, VecDeque<Value>) {
    let mut lines = VecDeque::new();
    let response = self.read_response_with(id, |line| lines.push_back(line));
    (response, lines)
  }

  pub(super) fn next_line_of_type(
    &mut self,
    lines: &mut VecDeque<Value>,
    line_type: &str,
  ) -> Value {
    if let Some(index) = lines.iter().position(|l| l["type"] == line_type) {
      return lines.remove(index).expect("indexed line");
    }
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
      assert!(Instant::now() < deadline, "no {line_type} line arrived");
      let line = self.read_line();
      if line["type"] == line_type {
        return line;
      }
    }
  }

  #[allow(dead_code)] // Restart tests select raw lines only.
  pub(super) fn take_session_event(
    &mut self,
    lines: &mut VecDeque<Value>,
    event_type: &str,
  ) -> Value {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
      assert!(Instant::now() < deadline, "no {event_type} event arrived");
      let mut line = self.next_line_of_type(lines, "session_event");
      if line["event"]["type"] == event_type {
        return line["event"].take();
      }
    }
  }
}
