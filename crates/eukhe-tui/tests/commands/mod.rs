//! Read one supervisor command at a time, borrowing fields until dispatch ends.
use serde_json::Value;
use std::io::{BufRead, BufReader};
use std::os::unix::net::UnixStream;

pub(super) struct Request(Value);

impl Request {
    pub(super) fn parts(&self) -> (&str, &str, &Value) {
        let command = &self.0["command"];
        let id = self.0["id"].as_str().unwrap_or_default();
        let kind = command["type"].as_str().unwrap_or_default();
        (id, kind, command)
    }
}

pub(super) fn read(stream: UnixStream) -> impl Iterator<Item = Request> {
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    std::iter::from_fn(move || loop {
        line.clear();
        match reader.read_line(&mut line) {
            Ok(0) | Err(_) => return None,
            Ok(_) => {
                if let Ok(frame) = serde_json::from_str(line.trim()) {
                    return Some(Request(frame));
                }
            }
        }
    })
}
