//! Synchronous JSONL client. Each response consumes preceding events.

use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

pub(crate) struct Client<
    const LINE_SECS: u64,
    const RESPONSE_SECS: u64,
    const CONNECT_SECS: u64 = 0,
> {
    pub(super) reader: BufReader<UnixStream>,
    writer: UnixStream,
}

impl<const LINE_SECS: u64, const RESPONSE_SECS: u64, const CONNECT_SECS: u64>
    Client<LINE_SECS, RESPONSE_SECS, CONNECT_SECS>
{
    #[allow(dead_code)] // Other suites inspect the hello frame themselves.
    pub(super) fn connect_checked(socket: &Path) -> Self {
        let (client, hello) = Self::connect(socket);
        assert_eq!(hello["type"], "daemon_hello");
        client
    }

    pub(super) fn connect(socket: &Path) -> (Self, Value) {
        let deadline = Instant::now() + Duration::from_secs(CONNECT_SECS);
        let stream = loop {
            match eukhe_types::platform::transport::connect_std(socket) {
                Ok(stream) => break stream,
                Err(_) if Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(20));
                }
                Err(error) => panic!("connect supervisor: {error}"),
            }
        };
        let write_stream = stream.try_clone().expect("clone socket");
        let mut client = Self {
            reader: BufReader::new(stream),
            writer: write_stream,
        };
        let hello = client.read_line();
        (client, hello)
    }

    pub(super) fn send(&mut self, value: &Value) {
        let mut line = serde_json::to_string(value).expect("serialize command");
        line.push('\n');
        self.writer.write_all(line.as_bytes()).expect("send");
        self.writer.flush().expect("flush");
    }

    pub(crate) fn send_command(&mut self, id: &str, command: &Value) {
        self.send(&json!({
            "type": "command",
            "id": id,
            "protocol": { "name": "eukhe.daemon", "version": 7 },
            "command": command,
        }));
    }

    pub(crate) fn read_line(&mut self) -> Value {
        let mut line = String::new();
        let deadline = Instant::now() + Duration::from_secs(LINE_SECS);
        self.reader
            .get_mut()
            .set_read_timeout(Some(Duration::from_millis(100)))
            .expect("set timeout");
        loop {
            match self.reader.read_line(&mut line) {
                Ok(0) => panic!("supervisor closed the connection"),
                Ok(_) if line.trim().is_empty() => line.clear(),
                Ok(_) => return serde_json::from_str(line.trim()).expect("parse response line"),
                Err(error) => {
                    assert!(
                        Instant::now() < deadline,
                        "timed out waiting for supervisor line: {error}"
                    );
                }
            }
        }
    }

    /// The whole response line of `command`, success or not.
    #[allow(dead_code)] // Some suites interleave commands before reading replies.
    pub(super) fn exchange(&mut self, id: &str, command: &Value) -> Value {
        self.send_command(id, command);
        self.read_response(id)
    }

    /// Send `command` and require a successful response.
    #[allow(dead_code)] // Only suites inspecting the full successful frame use this.
    pub(super) fn command(&mut self, id: &str, command: &Value) -> Value {
        let line = self.exchange(id, command);
        assert_eq!(line["success"], true, "{id} failed: {line}");
        line
    }

    /// One command's successful response data.
    #[allow(dead_code)] // Other suites inspect the full response or allow failures.
    pub(super) fn request_data(&mut self, id: &str, command: &Value) -> Value {
        let mut line = self.exchange(id, command);
        assert_eq!(line["success"], true, "{command} failed: {line}");
        line["data"].take()
    }

    #[allow(dead_code)] // Event-recording suites use read_response_with directly.
    pub(super) fn read_response(&mut self, id: &str) -> Value {
        self.read_response_with(id, drop)
    }

    pub(super) fn read_response_with(&mut self, id: &str, mut observe: impl FnMut(Value)) -> Value {
        let deadline = Instant::now() + Duration::from_secs(RESPONSE_SECS);
        loop {
            assert!(Instant::now() < deadline, "no response for id {id}");
            let line = self.read_line();
            if line.get("id").and_then(Value::as_str) == Some(id) {
                return line;
            }
            observe(line);
        }
    }
}
