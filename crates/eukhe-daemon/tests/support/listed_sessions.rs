use super::Client;
use serde_json::json;

impl Client {
    /// The active sessions the supervisor lists (active id + session id).
    pub(super) fn listed_sessions(&mut self) -> Vec<(String, String)> {
        let response = self.command("list", &json!({ "type": "list" }));
        response["data"]["sessions"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|summary| {
                (
                    summary["id"].as_str().unwrap_or_default().to_owned(),
                    summary["sessionId"].as_str().unwrap_or_default().to_owned(),
                )
            })
            .collect()
    }
}
