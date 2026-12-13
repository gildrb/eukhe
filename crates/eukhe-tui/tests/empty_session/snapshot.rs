use serde_json::{json, Value};

pub(crate) struct Snapshot<'a> {
    pub active: &'a str,
    pub session: &'a str,
    pub cwd: &'a str,
    pub name: &'a str,
    pub model: Value,
    pub streaming: bool,
    pub messages: &'a [Value],
}

impl<'a> From<&'a str> for Snapshot<'a> {
    fn from(name: &'a str) -> Self {
        Self {
            active: "s1",
            session: "sess-1",
            cwd: "/tmp",
            name,
            model: Value::Null,
            streaming: false,
            messages: &[],
        }
    }
}

impl Snapshot<'_> {
    pub(crate) fn data(self) -> Value {
        json!({
            "protocol": { "name": "eukhe.daemon", "version": 7 },
            "activeSessionId": self.active,
            "snapshot": {
                "activeSessionId": self.active,
                "summary": { "id": self.active, "cwd": self.cwd },
                "state": {
                    "activeSessionId": self.active,
                    "cwd": self.cwd,
                    "sessionId": self.session,
                    "sessionName": self.name,
                    "model": self.model,
                    "isStreaming": self.streaming,
                    "isCompacting": false,
                    "sessionActions": { "queuedCount": 0, "steering": [], "followUps": [] },
                },
                "messages": self.messages,
                "lastEventSequence": 0,
                "lastEventCursor": null,
            },
            "client": { "id": "mock", "capabilities": [] },
            "lastEventSequence": 0,
            "lastEventCursor": null,
        })
    }
}
