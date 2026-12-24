use serde_json::{json, Value};

pub const PARSE_ERROR: i64 = -32700;
pub const INVALID_REQUEST: i64 = -32600;
pub const METHOD_NOT_FOUND: i64 = -32601;
pub const INVALID_PARAMS: i64 = -32602;
pub const INTERNAL_ERROR: i64 = -32603;
pub const RESOURCE_NOT_FOUND: i64 = -32002;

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
  Response {
    id: Value,
    reply: Result<Value, Value>,
  },
}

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

pub fn response(id: &Value, result: &Value) -> Value {
  json!({ "jsonrpc": "2.0", "id": id, "result": result })
}

pub fn error_response(id: &Value, code: i64, message: &str, data: Option<&Value>) -> Value {
  let error = match data {
    Some(data) => json!({ "code": code, "message": message, "data": data }),
    None => json!({ "code": code, "message": message }),
  };
  json!({ "jsonrpc": "2.0", "id": id, "error": error })
}

pub(super) fn invalid_params(id: &Value, reason: &str) -> Value {
  error_response(
    id,
    INVALID_PARAMS,
    "Invalid params",
    Some(&json!({ "reason": reason })),
  )
}

pub fn session_not_found(id: &Value, session_id: &str) -> Value {
  error_response(
    id,
    RESOURCE_NOT_FOUND,
    "Resource not found",
    Some(&json!({ "sessionId": session_id })),
  )
}

pub fn method_not_found(id: &Value, method: &str) -> Value {
  error_response(
    id,
    METHOD_NOT_FOUND,
    &format!("\"Method not found\": {method}"),
    Some(&json!({ "method": method })),
  )
}

pub fn request(id: &Value, method: &str, params: &Value) -> Value {
  json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params })
}

pub fn notification(method: &str, params: &Value) -> Value {
  json!({ "jsonrpc": "2.0", "method": method, "params": params })
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn parses_request_notification_and_errors() {
    let request =
      parse_line(r#"{"jsonrpc":"2.0","id":7,"method":"initialize","params":{"a":1}}"#).unwrap();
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
      parse_line(r#"{"jsonrpc":"2.0","id":"p-1","result":{"outcome":{"outcome":"cancelled"}}}"#)
        .unwrap(),
      Incoming::Response {
        id: json!("p-1"),
        reply: Ok(json!({"outcome":{"outcome":"cancelled"}})),
      }
    );
    assert_eq!(
      parse_line(r#"{"jsonrpc":"2.0","id":"p-2","error":{"code":-32601,"message":"no"}}"#).unwrap(),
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
