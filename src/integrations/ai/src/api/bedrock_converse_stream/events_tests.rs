use serde_json::json;

use super::*;
use AssistantContentBlock::{Text, Thinking};

#[test]
fn interleaved_blocks_keep_live_prefixes_and_unfinished_content() -> Result<(), &'static str> {
  let model = crate::providers::all::get_builtin_model(
    "amazon-bedrock",
    "global.anthropic.claude-opus-4-6-v1",
  )
  .ok_or("missing Bedrock model")?;
  let stream = AssistantMessageEventStream::new();
  let mut output = crate::api::pending_message(&model, model.api.clone());
  let writer = stream.streaming_partial(&output);
  let partial = writer.partial();
  let mut blocks = StreamBlocks::new(writer);
  let delta = |blocks: &mut StreamBlocks, output: &mut AssistantMessage, index: i32, value| {
    let event = JsonObject::from_iter([
      ("contentBlockIndex".into(), JsonValue::from(index)),
      ("delta".into(), value),
    ]);
    blocks.handle_content_block_delta(&event, output, &stream);
  };
  delta(&mut blocks, &mut output, 3, json!({"text": "a"}));
  let prefix = partial.snapshot();
  for chunk in [json!({"text": "why"}), json!({"signature": "signed"})] {
    delta(
      &mut blocks,
      &mut output,
      5,
      json!({"reasoningContent": chunk}),
    );
  }
  let stop = JsonObject::from_iter([("contentBlockIndex".into(), json!(5))]);
  blocks.handle_content_block_stop(&stop, &mut output, &stream);
  delta(&mut blocks, &mut output, 3, json!({"text": "b"}));
  for chunk in [
    json!({"text": "before"}),
    json!({"redactedContent": "YQ=="}),
    json!({"redactedContent": "Yg=="}),
  ] {
    delta(
      &mut blocks,
      &mut output,
      7,
      json!({"reasoningContent": chunk}),
    );
  }
  assert_eq!(prefix.content, [Text(TextContent::new("a"))]);
  let live = partial.snapshot();
  let [Text(text), Thinking(signed), Thinking(hidden)] = live.content.as_slice() else {
    return Err("unexpected live content");
  };
  assert_eq!(&*text.text, "ab");
  assert_eq!(&*signed.thinking, "why");
  assert_eq!(signed.thinking_signature.as_deref(), Some("signed"));
  assert_eq!(&*hidden.thinking, "before[Reasoning redacted]");
  assert_eq!(hidden.redacted, Some(true));
  blocks.finalize(&mut output);
  let Some(Thinking(final_hidden)) = output.content.last() else {
    return Err("missing unfinished reasoning");
  };
  assert_eq!(final_hidden.thinking, hidden.thinking);
  assert_eq!(final_hidden.thinking_signature.as_deref(), Some("YWI="));
  assert_eq!(output.content.first(), live.content.first());
  Ok(())
}
