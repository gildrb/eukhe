use super::*;

#[test]
fn render_keeps_the_session_memory_blocks_only() {
  let layer = "a\n<!-- eukhe:harness-memory -->\nh1\nh2\n<!-- /eukhe:harness-memory -->\nb\n<!-- eukhe:chat-memory -->\nc1\n<!-- /eukhe:chat-memory -->\nz\n";
  assert_eq!(
    render_layer(layer, HarnessMemory::Harness),
    "a\nh1\nh2\nb\nz\n"
  );
  assert_eq!(render_layer(layer, HarnessMemory::Chat), "a\nb\nc1\nz\n");
}

/// No marker line reaches a rendered layer, whatever the memory.
#[test]
fn rendered_layers_carry_no_marker_lines() {
  for memory in [HarnessMemory::Chat, HarnessMemory::Harness] {
    let rendered = static_prefix(memory);
    assert!(!rendered.contains("<!-- eukhe:"), "a marker line leaked");
    assert!(!rendered.contains("<!-- /eukhe:"), "a marker line leaked");
  }
}
