use serde_json::{json, Value};

pub(super) fn messages() -> [Value; 2] {
    [
        json!({ "role": "user", "content": "hello", "timestamp": 1 }),
        json!({
            "role": "assistant",
            "content": [{ "type": "text", "text": "settled answer" }],
            "api": "scripted",
            "provider": "scripted",
            "model": "faux-1",
            "usage": {
                "input": 0, "output": 0, "cacheRead": 0, "cacheWrite": 0, "totalTokens": 0,
                "cost": { "input": 0, "output": 0, "cacheRead": 0, "cacheWrite": 0, "total": 0 },
            },
            "stopReason": "stop",
            "timestamp": 2,
        }),
    ]
}
