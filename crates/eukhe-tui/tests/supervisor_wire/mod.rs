use serde_json::{json, Value};
use std::io::Write;
use std::os::unix::net::UnixStream;

pub(super) fn write_json(writer: &mut UnixStream, value: &Value) {
    let mut line = serde_json::to_string(value).expect("serialize mock frame");
    line.push('\n');
    writer.write_all(line.as_bytes()).expect("write mock frame");
    writer.flush().expect("flush mock frame");
}

pub(super) fn hello(capabilities: Value) -> Value {
    let mut hello = json!({
        "type": "daemon_hello",
        "protocol": { "name": "eukhe.daemon", "version": 7 },
        "clientId": "mock",
    });
    hello["serverCapabilities"] = capabilities;
    hello
}
