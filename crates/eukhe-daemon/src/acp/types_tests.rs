use super::*;
use serde_json::json;

#[test]
fn initialize_result_matches_the_served_surface() {
  let value = serde_json::to_value(initialize_result("9.9.9", json!([{ "id": "m" }]))).unwrap();
  assert_eq!(
    value,
    json!({
        "protocolVersion": 1,
        "agentCapabilities": {
            "loadSession": true,
            "promptCapabilities": { "image": true, "audio": false, "embeddedContext": true },
            "mcpCapabilities": { "http": true, "sse": false },
            "sessionCapabilities": { "close": {}, "list": {}, "resume": {}, "delete": {} },
            "_meta": { "eukhe": {
                "version": "1.0",
                "features": ["run_report", "session_info", "budget", "acceptance", "undo", "diff", "effects"],
            }},
        },
        "authMethods": [{ "id": "m" }],
        "agentInfo": { "name": "eukhe", "title": "Eukhe", "version": "9.9.9" },
        "_meta": { "com.eukhe": {} },
    })
  );
}

#[test]
fn tool_kind_map_matches_the_ts_map() {
  assert_eq!(AcpToolKind::of_tool("python"), AcpToolKind::Execute);
  assert_eq!(AcpToolKind::of_tool("ipython"), AcpToolKind::Execute);
  assert_eq!(AcpToolKind::of_tool("bash"), AcpToolKind::Execute);
  assert_eq!(AcpToolKind::of_tool("read"), AcpToolKind::Read);
  assert_eq!(AcpToolKind::of_tool("edit"), AcpToolKind::Edit);
  assert_eq!(AcpToolKind::of_tool("write"), AcpToolKind::Edit);
  assert_eq!(AcpToolKind::of_tool("fetch"), AcpToolKind::Other);
}

#[test]
fn prompt_blocks_split_text_and_images() {
  let prompt = json!([
      { "type": "text", "text": "hello" },
      { "type": "image", "data": "AAAA", "mimeType": "image/png" },
      { "type": "resource", "resource": { "uri": "file:///x", "text": "body" } },
      { "type": "resource_link", "uri": "https://example" },
      { "type": "unknown", "nonsense": true },
  ]);
  let (text, images) = parse_prompt_blocks(prompt.as_array().unwrap()).unwrap();
  assert_eq!(text, "hello\nfile:///x\nbody\nhttps://example");
  assert_eq!(
    images,
    vec![ImageBlock {
      data: "AAAA".into(),
      mime_type: "image/png".into()
    }]
  );
}

#[test]
fn malformed_image_block_is_rejected() {
  let prompt = json!([{ "type": "image", "data": "AAAA" }]);
  let error = parse_prompt_blocks(prompt.as_array().unwrap()).unwrap_err();
  assert_eq!(error, PromptBlockError::InvalidImage);
}

#[test]
fn config_option_update_carries_the_ts_tag_and_payload() {
  let update = AcpSessionUpdate::ConfigOptionUpdate {
    config_options: vec![super::super::config_options::SessionConfigOption {
      id: "model".to_string(),
      name: "Model".to_string(),
      kind: "select",
      category: "model".to_string(),
      current_value: r#"["faux","faux-1"]"#.to_string(),
      options: vec![super::super::config_options::SessionConfigSelectOption {
        value: r#"["faux","faux-1"]"#.to_string(),
        name: "Faux Model (faux)".to_string(),
      }],
    }],
  };
  let value = update.to_bare_value();
  assert_eq!(value["sessionUpdate"], "config_option_update");
  assert_eq!(value["configOptions"][0]["id"], "model");
  assert_eq!(value["configOptions"][0]["type"], "select");
  assert_eq!(
    value["configOptions"][0]["currentValue"],
    r#"["faux","faux-1"]"#
  );
  assert_eq!(
    value["configOptions"][0]["options"][0]["value"],
    r#"["faux","faux-1"]"#
  );
}

#[test]
fn update_variants_carry_the_ts_tags() {
  let chunk = AcpSessionUpdate::AgentMessageChunk {
    message_id: "m1".into(),
    content: TextBlock::new("hi"),
  };
  assert_eq!(
    chunk.to_bare_value()["sessionUpdate"],
    "agent_message_chunk"
  );
  let call = AcpSessionUpdate::ToolCall(ToolCallStart {
    tool_call_id: "t1".into(),
    title: "Python cell".into(),
    name: "python".into(),
    kind: AcpToolKind::Execute,
    status: AcpToolStatus::InProgress,
    raw_input: json!({ "code": "1+1" }),
    locations: Vec::new(),
    content: Vec::new(),
  });
  assert_eq!(
    call.to_bare_value(),
    json!({
        "sessionUpdate": "tool_call",
        "toolCallId": "t1",
        "title": "Python cell",
        "name": "python",
        "kind": "execute",
        "status": "in_progress",
        "rawInput": { "code": "1+1" },
    })
  );
  assert_eq!(
    [
      AcpSessionUpdate::TitleUpdate { title: None }.method(),
      AcpSessionUpdate::SessionInfoUpdate { meta: json!({}) }.method(),
    ],
    [UpdateMethod::SessionUpdate, UpdateMethod::EukheSessionInfo]
  );
  let update = AcpSessionUpdate::ToolCallUpdate {
    tool_call_id: "t1".into(),
    status: Some(AcpToolStatus::Completed),
    content: Some(vec![ToolCallContent::new("42")]),
    meta: None,
  };
  let value = update.to_bare_value();
  assert_eq!(value["sessionUpdate"], "tool_call_update");
  assert_eq!(value["status"], "completed");
  assert_eq!(value["content"][0]["type"], "content");
  assert_eq!(value["content"][0]["content"]["text"], "42");
}
