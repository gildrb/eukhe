//! Line-delimited JSON-RPC 2.0 framing for the ACP stdio transport.
//!
//! One JSON object per line. Requests carry `method` + `params` + `id`;
//! responses carry exactly one of `result` / `error`; notifications omit
//! `id`. Parse failures answer with the JSON-RPC error codes so a client
//! never sees a dropped line. A response is the editor's answer to a
//! request this agent sent it (`session/request_permission`).

use serde_json::{json, Value};

/// The request could not be parsed as JSON.
pub const PARSE_ERROR: i64 = -32700;
/// The JSON is valid but not a JSON-RPC message.
pub const INVALID_REQUEST: i64 = -32600;
/// The method is not part of the served ACP surface.
pub const METHOD_NOT_FOUND: i64 = -32601;
/// The method exists but a parameter failed validation.
pub const INVALID_PARAMS: i64 = -32602;
/// A handler failed while processing the request.
pub const INTERNAL_ERROR: i64 = -32603;
/// ACP: the named resource (a session) does not exist.
pub const RESOURCE_NOT_FOUND: i64 = -32002;

/// One incoming frame off the stdio stream.
#[derive(Debug, Clone, PartialEq)]
pub enum Incoming {
    Request {
        id: Value,
        method: String,
        params: Value,
    },
    Notification {
        method: String,
        params: Value,
    },
    /// The editor's answer to a request this agent sent: `Ok` carries its
    /// `result`, `Err` its `error` object.
    Response {
        id: Value,
        reply: Result<Value, Value>,
    },
}

/// Parse one line into an incoming message. `Err` carries the error
/// response value to write back (JSON-RPC requires an answer even for
/// malformed input, with `id: null` when the id is unknowable).
pub fn parse_line(line: &str) -> Result<Incoming, Value> {
    let trimmed = line.trim();
    let bad_request = || error_response(&Value::Null, INVALID_REQUEST, "Invalid Request", None);
    let value: Value = match serde_json::from_str(trimmed) {
        Ok(value) => value,
        Err(_) => {
            return Err(error_response(
                &Value::Null,
                PARSE_ERROR,
                "Parse error",
                None,
            ))
        }
    };
    let Value::Object(object) = value else {
        return Err(bad_request());
    };
    if object.get("jsonrpc").and_then(Value::as_str) != Some("2.0") {
        return Err(bad_request());
    }
    let Some(method) = object.get("method").and_then(Value::as_str) else {
        let id = object.get("id").filter(|id| !id.is_null());
        return match (id, object.get("result"), object.get("error")) {
            (Some(id), Some(result), None) => Ok(Incoming::Response {
                id: id.clone(),
                reply: Ok(result.clone()),
            }),
            (Some(id), None, Some(error)) => Ok(Incoming::Response {
                id: id.clone(),
                reply: Err(error.clone()),
            }),
            _ => Err(bad_request()),
        };
    };
    let params = object.get("params").cloned().unwrap_or_else(|| json!({}));
    match object.get("id") {
        Some(Value::Null) | None => Ok(Incoming::Notification {
            method: method.to_string(),
            params,
        }),
        Some(id) => Ok(Incoming::Request {
            id: id.clone(),
            method: method.to_string(),
            params,
        }),
    }
}

/// A successful response frame.
pub fn response(id: &Value, result: &Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "result": result })
}

/// An error response frame. `data` rides under the error object.
pub fn error_response(id: &Value, code: i64, message: &str, data: Option<&Value>) -> Value {
    let error = match data {
        Some(data) => json!({ "code": code, "message": message, "data": data }),
        None => json!({ "code": code, "message": message }),
    };
    json!({ "jsonrpc": "2.0", "id": id, "error": error })
}

/// A request parameter failed validation. ACP carries the reason in `data`.
pub(super) fn invalid_params(id: &Value, reason: &str) -> Value {
    error_response(
        id,
        INVALID_PARAMS,
        "Invalid params",
        Some(&json!({ "reason": reason })),
    )
}

/// ACP's answer for a session this agent does not know: `-32002` with the
/// id (a client's `session/close` of it then resolves as closed).
pub fn session_not_found(id: &Value, session_id: &str) -> Value {
    error_response(
        id,
        RESOURCE_NOT_FOUND,
        "Resource not found",
        Some(&json!({ "sessionId": session_id })),
    )
}

/// The answer for a method this agent does not serve, as the ACP SDK
/// words it.
pub fn method_not_found(id: &Value, method: &str) -> Value {
    error_response(
        id,
        METHOD_NOT_FOUND,
        &format!("\"Method not found\": {method}"),
        Some(&json!({ "method": method })),
    )
}

/// A request frame this agent sends the editor; its answer comes back as
/// an [`Incoming::Response`] with the same `id`.
pub fn request(id: &Value, method: &str, params: &Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params })
}

/// A notification frame (no id, no response expected).
pub fn notification(method: &str, params: &Value) -> Value {
    json!({ "jsonrpc": "2.0", "method": method, "params": params })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_request_notification_and_errors() {
        let request =
            parse_line(r#"{"jsonrpc":"2.0","id":7,"method":"initialize","params":{"a":1}}"#)
                .unwrap();
        assert_eq!(
            request,
            Incoming::Request {
                id: json!(7),
                method: "initialize".to_string(),
                params: json!({"a":1})
            }
        );
        let notification =
            parse_line(r#"{"jsonrpc":"2.0","method":"session/cancel","params":{"sessionId":"s"}}"#)
                .unwrap();
        assert_eq!(
            notification,
            Incoming::Notification {
                method: "session/cancel".to_string(),
                params: json!({"sessionId":"s"})
            }
        );
        let parse_error = parse_line("not json").unwrap_err();
        assert_eq!(parse_error["error"]["code"], PARSE_ERROR);
        let invalid = parse_line(r#"{"id":3,"result":null}"#).unwrap_err();
        assert_eq!(invalid["error"]["code"], INVALID_REQUEST);
        let both = parse_line(r#"{"jsonrpc":"2.0","id":3,"result":{},"error":{}}"#).unwrap_err();
        assert_eq!(both["error"]["code"], INVALID_REQUEST);
        let no_id = parse_line(r#"{"jsonrpc":"2.0","result":{}}"#).unwrap_err();
        assert_eq!(no_id["error"]["code"], INVALID_REQUEST);
    }

    #[test]
    fn parses_the_editor_answers() {
        assert_eq!(
            parse_line(
                r#"{"jsonrpc":"2.0","id":"p-1","result":{"outcome":{"outcome":"cancelled"}}}"#
            )
            .unwrap(),
            Incoming::Response {
                id: json!("p-1"),
                reply: Ok(json!({"outcome":{"outcome":"cancelled"}})),
            }
        );
        assert_eq!(
            parse_line(r#"{"jsonrpc":"2.0","id":"p-2","error":{"code":-32601,"message":"no"}}"#)
                .unwrap(),
            Incoming::Response {
                id: json!("p-2"),
                reply: Err(json!({"code":-32601,"message":"no"})),
            }
        );
    }

    #[test]
    fn response_shapes() {
        assert_eq!(
            response(&json!(1), &json!({"stopReason": "end_turn"})),
            json!({"jsonrpc":"2.0","id":1,"result":{"stopReason":"end_turn"}})
        );
        assert_eq!(
            error_response(
                &json!(2),
                INVALID_PARAMS,
                "Invalid params",
                Some(&json!({"details": "x"}))
            ),
            json!({"jsonrpc":"2.0","id":2,"error":{"code":-32602,"message":"Invalid params","data":{"details":"x"}}})
        );
        assert_eq!(
            notification("session/update", &json!({"sessionId": "s"})),
            json!({"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"s"}})
        );
    }
}
