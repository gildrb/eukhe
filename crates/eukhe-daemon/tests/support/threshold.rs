use serde_json::{json, Value};

/// Above the 127,500-token threshold for this fixture.
pub(super) fn crossing_usage() -> Value {
    json!({
        "prompt_tokens": 127_900, "completion_tokens": 10, "total_tokens": 127_910,
        "prompt_tokens_details": {"cached_tokens": 80},
    })
}

pub(super) fn is_summarizer_request(body: &Value) -> bool {
    body["messages"].as_array().is_some_and(|messages| {
        messages.iter().any(|message| {
            let content = &message["content"];
            content
                .as_str()
                .or_else(|| content[0]["text"].as_str())
                .is_some_and(|text| text.contains("context summarization assistant"))
        })
    })
}
