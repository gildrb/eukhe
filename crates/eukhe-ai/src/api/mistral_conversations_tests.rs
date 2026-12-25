use super::*;

#[test]
fn derives_nine_char_ids() {
  assert_eq!(derive_mistral_tool_call_id("abc123456", 0), "abc123456");
  assert_eq!(derive_mistral_tool_call_id("call_abc|123456", 0).len(), 9);
  let mut normalizer = ToolCallIdNormalizer::default();
  let first = normalizer.normalize("call|1");
  assert_eq!(normalizer.normalize("call|1"), first);
}
