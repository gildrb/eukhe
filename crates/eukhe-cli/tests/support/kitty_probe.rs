use serde_json::{json, Value};
use std::io::Write;

pub(super) fn write_json(writer: &mut std::os::unix::net::UnixStream, value: &Value) {
    let mut line = serde_json::to_string(value).expect("serialize mock frame");
    line.push('\n');
    writer.write_all(line.as_bytes()).expect("write mock frame");
    writer.flush().expect("flush mock frame");
}

pub(super) fn attach_data(id: &str) -> Value {
    let messages: Vec<Value> = (0..4_u64)
        .map(|index| {
            let text = json!([{ "type": "text", "text": format!("row {index}") }]);
            if index % 2 == 0 {
                json!({ "role": "user", "content": text, "timestamp": index })
            } else {
                json!({
                    "role": "assistant",
                    "content": text,
                    "api": "faux",
                    "provider": "faux",
                    "model": "faux-1",
                    "usage": eukhe_types::pi_ai::Usage::default(),
                    "stopReason": "stop",
                    "timestamp": index,
                })
            }
        })
        .collect();
    json!({
        "type": "response",
        "id": id,
        "command": "attach",
        "success": true,
        "data": {
            "protocol": { "name": "eukhe.daemon", "version": 7 },
            "activeSessionId": "s1",
            "snapshot": {
                "activeSessionId": "s1",
                "summary": { "id": "s1", "cwd": "/tmp" },
                "state": {
                    "activeSessionId": "s1",
                    "cwd": "/tmp",
                    "sessionId": "sess-1",
                    "sessionName": "kitty early typing",
                    "model": null,
                    "isStreaming": false,
                    "isCompacting": false,
                    "sessionActions": { "queuedCount": 0, "steering": [], "followUps": [] },
                },
                "messages": messages,
                "lastEventSequence": 0,
                "lastEventCursor": null,
            },
            "client": { "id": "mock", "capabilities": [] },
            "lastEventSequence": 0,
            "lastEventCursor": null,
        },
    })
}

pub(super) fn find_subsequence(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() {
        return None;
    }
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

pub(super) fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    find_subsequence(haystack, needle).is_some()
}

pub(super) fn find_subsequence_all(haystack: &[u8], needle: &[u8]) -> Vec<usize> {
    let mut found = Vec::new();
    if needle.is_empty() {
        return found;
    }
    let mut at = 0;
    while let Some(offset) = find_subsequence(&haystack[at..], needle) {
        found.push(at + offset);
        at += offset + needle.len();
    }
    found
}
