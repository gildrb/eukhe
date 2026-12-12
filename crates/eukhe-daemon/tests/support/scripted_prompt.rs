use super::Client;
use serde_json::Value;
use std::time::{Duration, Instant};

impl Client {
    /// Read lines until one has the given `type`; other lines are skipped.
    pub(super) fn read_line_of_type(&mut self, line_type: &str) -> Value {
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            assert!(Instant::now() < deadline, "no {line_type} line arrived");
            let line = self.read_line();
            if line["type"] == line_type {
                return line;
            }
        }
    }

    /// Drive one prompt to its final scripted text: send, await the ack,
    /// then read streamed session events to the turn end. The reply is the
    /// turn's assistant message: a boot notice of the session's kernel (a
    /// write placed at the next boundary) lands in the reply's own commit
    /// when the boot finishes during the turn, and streams after the reply
    /// inside the same turn.
    pub(super) fn prompt_and_final_text(&mut self, id: &str, command: &Value) -> String {
        self.send_command(id, command);
        let mut final_text = String::new();
        let mut acked = false;
        let mut turn_ended = false;
        let deadline = Instant::now() + Duration::from_secs(20);
        while !(acked && turn_ended) {
            assert!(Instant::now() < deadline, "prompt {id} never settled");
            let line = self.read_line();
            if line.get("id").and_then(Value::as_str) == Some(id) {
                assert_eq!(line["success"], true, "prompt failed: {line}");
                acked = true;
                continue;
            }
            if line["type"] == "session_event" {
                match line["event"]["type"].as_str() {
                    Some("message_end") if line["event"]["message"]["role"] == "assistant" => {
                        // pi-ai assistant content is a block array (the old
                        // scripted engine emitted a plain string).
                        final_text = line["event"]["message"]["content"][0]["text"]
                            .as_str()
                            .unwrap_or_default()
                            .to_string();
                    }
                    Some("turn_end") => turn_ended = true,
                    _ => {}
                }
            }
        }
        final_text
    }
}
