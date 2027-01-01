#[test]
fn the_row_type_and_id_decide_even_if_generated_keys_disagree() {
  use eukhe_ai::model_catalog::{flatten_chat_model_catalog, parse_model_groups};

  let groups = parse_model_groups(
    r#"{
    "group": {
      "image:wrong": {"type":"chat","id":"actual","name":"First","api":"openai-responses","provider":"openai","baseUrl":"","input":["text"],"cost":{"input":0,"output":0,"cacheRead":0,"cacheWrite":0},"reasoning":false,"contextWindow":10,"maxTokens":5},
      "chat:absent": {"id":"absent","name":"Missing type","api":"openai-responses","provider":"openai","baseUrl":"","input":["text"],"cost":{"input":0,"output":0,"cacheRead":0,"cacheWrite":0},"reasoning":false,"contextWindow":10,"maxTokens":5},
      "chat:incomplete": {"type":"chat"},
      "chat:other": {"type":"classifier","id":"other"}
    }
  }"#,
  );
  let chat = flatten_chat_model_catalog("openai", &groups);
  assert_eq!(
    chat.keys().map(String::as_str).collect::<Vec<_>>(),
    ["actual"]
  );
  assert_eq!(chat["actual"].name.as_ref(), "First");
}
