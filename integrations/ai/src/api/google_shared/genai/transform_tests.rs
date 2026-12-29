use super::*;

#[test]
fn mldev_body_follows_sdk_key_order() {
  let params = json!({
      "model": "gemini-2.5-flash",
      "contents": [
          { "role": "model", "parts": [
              { "functionCall": { "name": "bash", "args": { "c": 1 }, "id": "x" }, "thoughtSignature": "AAAA" },
              { "inlineData": { "mimeType": "image/png", "data": "abc" } }
          ] }
      ],
      "config": {
          "temperature": 0.5,
          "maxOutputTokens": 10,
          "systemInstruction": "be nice",
          "tools": [{ "functionDeclarations": [{ "name": "bash", "description": "d", "parametersJsonSchema": {} }] }],
          "toolConfig": { "functionCallingConfig": { "mode": "AUTO" } },
          "thinkingConfig": { "includeThoughts": true }
      }
  });
  let request = generate_content_parameters_to_mldev(&params).unwrap();
  assert_eq!(request.model, "models/gemini-2.5-flash");
  assert_eq!(
            crate::utils::js::json_stringify(&JsonValue::Object(request.body)),
            json!({
                "contents": [{ "parts": [
                    { "functionCall": { "args": { "c": 1 }, "id": "x", "name": "bash" }, "thoughtSignature": "AAAA" },
                    { "inlineData": { "data": "abc", "mimeType": "image/png" } }
                ], "role": "model" }],
                "systemInstruction": { "parts": [{ "text": "be nice" }], "role": "user" },
                "tools": [{ "functionDeclarations": [{ "name": "bash", "description": "d", "parametersJsonSchema": {} }] }],
                "toolConfig": { "functionCallingConfig": { "mode": "AUTO" } },
                "generationConfig": { "temperature": 0.5, "maxOutputTokens": 10, "thinkingConfig": { "includeThoughts": true } }
            })
            .to_string()
        );
}

#[test]
fn vertex_keeps_function_call_and_inline_data_order() {
  let params = json!({
      "model": "gemini-3-flash-preview",
      "contents": [{ "role": "model", "parts": [
          { "functionCall": { "name": "bash", "args": {}, "id": "x" } },
          { "inlineData": { "mimeType": "image/png", "data": "abc" } }
      ] }],
      "config": {}
  });
  let request = generate_content_parameters_to_vertex(&params).unwrap();
  assert_eq!(
    request.model,
    "publishers/google/models/gemini-3-flash-preview"
  );
  assert_eq!(
    JsonValue::Object(request.body).to_string(),
    json!({
        "contents": [{ "parts": [
            { "functionCall": { "name": "bash", "args": {}, "id": "x" } },
            { "inlineData": { "mimeType": "image/png", "data": "abc" } }
        ], "role": "model" }],
        "generationConfig": {}
    })
    .to_string()
  );
}

#[test]
fn empty_contents_are_rejected() {
  let error = generate_content_parameters_to_mldev(&json!({
      "model": "gemini-2.5-flash",
      "contents": [],
      "config": {}
  }))
  .err()
  .unwrap();
  assert_eq!(error.to_string(), "contents are required");
}
