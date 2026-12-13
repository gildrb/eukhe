pub(super) mod snapshot;

use serde_json::{json, Value};
use snapshot::Snapshot;

pub(super) fn attach_data<'a>(id: &str, session: impl Into<Snapshot<'a>>) -> Value {
    json!({
        "type": "response",
        "id": id,
        "command": "attach",
        "success": true,
        "data": session.into().data(),
    })
}
