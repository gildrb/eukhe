use super::*;

#[test]
fn the_two_stored_row_shapes_render_their_channels_faithfully() {
  // The healthy row (trimmed): the reasoning rides a `thinking` block
  // with the reasoning_content signature.
  let healthy_row: eukhe_types::ai::AssistantMessage = wire(complete_message(json!({
      "role": "assistant",
      "model": "internal/glm-5.3-fast",
      "stopReason": "stop",
      "content": [
          { "type": "thinking", "thinking": "The operator asks: why do we need the nightly cron again?", "thinkingSignature": "reasoning_content" },
          { "type": "text", "text": "**The nightly cron exists for three reasons.**" }
      ]
  })));
  // The content-only row (trimmed): the reasoning prose merged into the
  // text block -- no thinking block at all.
  let leak_row: eukhe_types::ai::AssistantMessage = wire(complete_message(json!({
      "role": "assistant",
      "model": "internal/glm-5.3-fast",
      "stopReason": "stop",
      "content": [
          { "type": "text", "text": "The domain-flip PR is green. The plan: let me execute." }
      ]
  })));
  // The decode (the store-row classifier): the healthy row keeps both
  // blocks, the content-only row only the text.
  let (healthy_blocks, healthy_calls) = assistant_message_parts(&healthy_row);
  assert_eq!(
    healthy_blocks,
    vec![
      MessageBlock::Thinking(
        "The operator asks: why do we need the nightly cron again?".to_string()
      ),
      MessageBlock::Text("**The nightly cron exists for three reasons.**".to_string()),
    ],
    "the healthy row decodes to its thinking and text blocks"
  );
  assert_eq!(healthy_calls.len(), 0);
  let (leak_blocks, leak_calls) = assistant_message_parts(&leak_row);
  assert_eq!(
    leak_blocks,
    vec![MessageBlock::Text(
      "The domain-flip PR is green. The plan: let me execute.".to_string()
    )],
    "the content-only row decodes to a single text block"
  );
  assert_eq!(leak_calls.len(), 0);

  let frame_text = |view: &mut crate::render::view::AgentView| -> Vec<String> {
    view.render_transcript(80).iter().map(line_text).collect()
  };

  let mut view = test_view();
  for entry in assistant_value_to_entries(&healthy_row) {
    view.push_entry(entry);
  }
  let summary = "   + thinking: The operator asks: why do we need the nightly cron again?";
  view.detail = crate::transcript::chat::Detail::Overview;
  let frame = frame_text(&mut view);
  assert_eq!(
    frame
      .iter()
      .filter(|row| row.contains("nightly cron again"))
      .map(|row| row.trim_end())
      .collect::<Vec<_>>(),
    vec![summary],
    "the thinking is one summary row at overview: {frame:?}"
  );
  for detail in [
    crate::transcript::chat::Detail::Overview,
    crate::transcript::chat::Detail::Details,
  ] {
    view.detail = detail;
    let frame = frame_text(&mut view);
    assert!(
      frame.iter().any(|row| row.contains("nightly cron again")),
      "the thinking renders at {detail:?}: {frame:?}"
    );
    assert!(
      frame
        .iter()
        .any(|row| row.contains("nightly cron exists for three reasons")),
      "the text block renders at every level: {frame:?}"
    );
  }
  view.detail = crate::transcript::chat::Detail::All;
  let opened = frame_text(&mut view);
  assert!(
    opened
      .iter()
      .any(|row| row.trim_end().contains("nightly cron again") && row.contains("| ")),
    "`all` opens the block: {opened:?}"
  );

  let mut leak_view = test_view();
  for entry in assistant_value_to_entries(&leak_row) {
    leak_view.push_entry(entry);
  }
  leak_view.detail = crate::transcript::chat::Detail::Overview;
  let leak_collapsed = frame_text(&mut leak_view);
  assert!(
    leak_collapsed
      .iter()
      .any(|row| row.contains("The domain-flip PR is green")),
    "the merged reasoning renders as plain assistant text: {leak_collapsed:?}"
  );
  leak_view.detail = crate::transcript::chat::Detail::All;
  let leak_expanded = frame_text(&mut leak_view);
  let strip_label = |rows: &[String]| -> Vec<String> {
    rows
      .iter()
      .filter(|row| !row.contains(" mode ("))
      .cloned()
      .collect()
  };
  assert_eq!(
    strip_label(&leak_collapsed),
    strip_label(&leak_expanded),
    "the text-only row renders identically at every detail level"
  );
}
