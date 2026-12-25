use super::*;

#[test]
fn success_absent_data_omits_the_key() {
  let response = success(None, "prompt", ResponseData::Absent);
  assert_eq!(response["type"], "response");
  assert_eq!(response["command"], "prompt");
  assert_eq!(response["success"], true);
  assert!(response.get("data").is_none(), "absent data omits the key");
  assert!(response.get("id").is_none(), "absent id omits the key");
}

#[test]
fn success_null_data_keeps_the_key() {
  let response = success(
    Some(&json!("cmd-1")),
    "cycle_model",
    ResponseData::Present(Value::Null),
  );
  assert_eq!(response["id"], "cmd-1");
  assert_eq!(response["data"], Value::Null, "null data keeps the key");
}

#[test]
fn parse_errors_carry_the_ts_prefix() {
  match parse_line("{nope") {
    ParsedLine::ParseError(response) => {
      assert_eq!(response["command"], "parse");
      assert_eq!(response["success"], false);
      assert!(
        response["error"]
          .as_str()
          .unwrap()
          .starts_with("Failed to parse command:"),
        "the TS error prefix is the contract"
      );
    }
    other @ ParsedLine::Command(_) => panic!("expected a parse error, got {other:?}"),
  }
  match parse_line("[1, 2]") {
    ParsedLine::ParseError(response) => {
      assert_eq!(
        response["error"],
        "Invalid command: expected an object with a string type"
      );
    }
    other @ ParsedLine::Command(_) => panic!("expected a parse error, got {other:?}"),
  }
}

#[test]
fn commands_parse_with_id_echo() {
  let ParsedLine::Command(command) =
    parse_line(r#"{"id": "q1", "type": "prompt", "message": "hi", "streamingBehavior": "steer"}"#)
  else {
    panic!("expected a command");
  };
  assert_eq!(command.id, Some(json!("q1")));
  assert_eq!(command.command, "prompt");
  assert_eq!(
    command_streaming_behavior(&command.payload),
    Some(WhenBusy::Steer)
  );
}

#[test]
fn images_follow_the_text_block() {
  let payload = json!({
      "images": [
          { "type": "image", "data": "aGk=", "mimeType": "image/png" },
          { "type": "image", "data": "bm8=" },
      ],
  });
  let content = command_content("look", command_images(&payload));
  assert_eq!(
    serde_json::to_value(&content).unwrap(),
    json!([
        { "type": "text", "text": "look" },
        { "type": "image", "data": "aGk=", "mimeType": "image/png" },
    ])
  );
  assert_eq!(
    command_content("plain", Vec::new()),
    UserContent::Text("plain".to_string())
  );
}
