use super::*;

#[test]
fn the_terminal_method_follows_the_client_capability() {
  let ids = |params: Value| {
    auth_methods(TerminalLogin::of_initialize(&params))
      .as_array()
      .map_or_default(|methods| {
        methods
          .iter()
          .map(|method| method["id"].as_str().unwrap_or_default().to_string())
          .collect::<Vec<_>>()
      })
  };
  assert_eq!(
    [
      ids(json!({ "clientCapabilities": {} })),
      ids(json!({ "clientCapabilities": { "auth": { "terminal": true } } })),
    ],
    [
      vec![AGENT_METHOD_ID.to_string()],
      vec![AGENT_METHOD_ID.to_string(), TERMINAL_METHOD_ID.to_string()],
    ]
  );
}
