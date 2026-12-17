//! The text an SDK-shaped API error carries (TS `APIError.makeMessage`).
//!
//! Both SDK-shaped dialects build the same message from a status, an error
//! body and a caller message: the body's `message` when it is truthy (a
//! string as written, any other value stringified), else the whole body when
//! truthy, else the caller's message; a status prefixes it unless the message
//! already is the whole text. JavaScript's falsy `0` counts as no status.

use eukhe_types::pi_ai::JsonValue;

use crate::utils::js::{js_truthy, json_stringify};

/// The message for a failed request.
pub(crate) fn sdk_error_message(
    status: Option<u16>,
    error: Option<&JsonValue>,
    message: Option<&str>,
) -> String {
    let text: Option<String> = error
        .and_then(|error| error.get("message"))
        .filter(|value| js_truthy(value))
        .map(|value| match value {
            JsonValue::String(text) => text.clone(),
            other => json_stringify(other),
        })
        .or_else(|| error.filter(|error| js_truthy(error)).map(json_stringify))
        .or_else(|| message.map(str::to_owned));
    let text = text.filter(|text| !text.is_empty());
    match (status.filter(|status| *status != 0), text) {
        (Some(status), Some(text)) => format!("{status} {text}"),
        (Some(status), None) => format!("{status} status code (no body)"),
        (None, Some(text)) => text,
        (None, None) => "(no status code or body)".to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_body_message_precedes_the_whole_body_and_the_caller_message() {
        assert_eq!(
            sdk_error_message(
                Some(400),
                Some(&serde_json::json!({"message": "bad"})),
                Some("x")
            ),
            "400 bad"
        );
        assert_eq!(
            sdk_error_message(Some(429), Some(&serde_json::json!({"code": 1})), None),
            r#"429 {"code":1}"#
        );
        assert_eq!(sdk_error_message(Some(500), None, Some("oops")), "500 oops");
    }

    #[test]
    fn an_empty_or_absent_text_keeps_the_status_spelling() {
        assert_eq!(
            sdk_error_message(Some(429), None, Some("")),
            "429 status code (no body)"
        );
        assert_eq!(
            sdk_error_message(None, None, None),
            "(no status code or body)"
        );
        assert_eq!(
            sdk_error_message(Some(0), None, Some("oops")),
            "oops",
            "JavaScript's falsy zero means no status"
        );
    }
}
