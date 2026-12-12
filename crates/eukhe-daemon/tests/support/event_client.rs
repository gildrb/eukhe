//! Synchronous supervisor commands with a session event log.
#[path = "command_client.rs"]
mod command_client;

use serde_json::Value;
use std::io::BufRead;
use std::path::Path;
use std::time::{Duration, Instant};

pub(super) struct Client<const LINE: u64, const RESPONSE: u64> {
    pub(super) wire: command_client::Client<LINE, RESPONSE>,
    pub(super) events: Vec<Value>,
}

pub(super) fn collect(events: &mut Vec<Value>, mut frame: Value) {
    if frame["type"] == "session_event" {
        events.push(frame["event"].take());
    }
}

impl<const LINE: u64, const RESPONSE: u64> Client<LINE, RESPONSE> {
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

    #[allow(dead_code)] // Only suites using this wait policy call it.
    pub(super) fn drain_for(&mut self, window: Duration) {
        let deadline = Instant::now() + window;
        self.wire
            .reader
            .get_mut()
            .set_read_timeout(Some(Duration::from_millis(50)))
            .expect("timeout");
        let mut line = String::new();
        loop {
            match self.wire.reader.read_line(&mut line) {
                Ok(0) => return,
                Ok(_) if line.trim().is_empty() => line.clear(),
                Ok(_) => {
                    if let Ok(event) = serde_json::from_str::<Value>(line.trim()) {
                        collect(&mut self.events, event);
                    }
                    line.clear();
                }
                Err(_) => {}
            }
            if Instant::now() >= deadline {
                return;
            }
        }
    }

    #[allow(dead_code)] // Only suites using this wait policy call it.
    pub(super) fn wait_for_event(
        &mut self,
        budget: Duration,
        context: &str,
        probe: impl Fn(&Value) -> bool,
    ) {
        let deadline = Instant::now() + budget;
        loop {
            self.drain_for(Duration::from_millis(200));
            if self.events.iter().any(&probe) {
                return;
            }
            assert!(
                Instant::now() < deadline,
                "{context} never arrived; events: {:#?}",
                self.events
            );
        }
    }

    #[allow(dead_code)] // Only suites using this wait policy call it.
    pub(super) fn drain_until_quiet(&mut self, quiet: Duration, budget: Duration) {
        let deadline = Instant::now() + budget;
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
