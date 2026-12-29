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
