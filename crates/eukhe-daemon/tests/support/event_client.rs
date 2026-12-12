//! Synchronous supervisor commands with a session event log.
#[path = "command_client.rs"]
mod command_client;

use serde_json::Value;
use std::io::BufRead;
use std::path::Path;
use std::time::{Duration, Instant};

pub(super) struct Client<const LINE: u64, const RESPONSE: u64, const DRAIN: u64> {
    pub(super) wire: command_client::Client<LINE, RESPONSE>,
    pub(super) events: Vec<Value>,
}

pub(super) fn collect(events: &mut Vec<Value>, mut frame: Value) {
    if frame["type"] == "session_event" {
        events.push(frame["event"].take());
    }
}

impl<const LINE: u64, const RESPONSE: u64, const DRAIN: u64> Client<LINE, RESPONSE, DRAIN> {
    pub(super) fn connect(socket: &Path) -> Self {
        let (wire, hello) = command_client::Client::connect(socket);
        assert_eq!(hello["type"], "daemon_hello");
        Self {
            wire,
            events: Vec::new(),
        }
    }

    pub(super) fn request(&mut self, id: &str) -> Value {
        self.wire
            .read_response_with(id, |frame| collect(&mut self.events, frame))
    }

    #[allow(dead_code)] // Some tests interleave commands before reading responses.
    pub(super) fn send(&mut self, id: &str, command: &Value) -> Value {
        self.wire.send_command(id, command);
        self.request(id)
    }

    pub(super) fn drain_events(&mut self, quiet: Duration) {
        let deadline = Instant::now() + Duration::from_secs(DRAIN);
        let mut last_line = Instant::now();
        let mut line = String::new();
        loop {
            assert!(Instant::now() < deadline, "event drain timed out");
            match self.wire.reader.read_line(&mut line) {
                Ok(0) => return,
                Ok(_) => {
                    collect(
                        &mut self.events,
                        serde_json::from_str(line.trim()).expect("parse line"),
                    );
                    last_line = Instant::now();
                    line.clear();
                }
                Err(_) if last_line.elapsed() >= quiet => return,
                Err(_) => {}
            }
        }
    }
}
