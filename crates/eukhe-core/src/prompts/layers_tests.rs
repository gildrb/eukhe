use super::*;

#[test]
fn static_prefix_is_layer_composition() {
  let prefix = static_prefix(HarnessMemory::Harness);
  // Exact composition: the three constant layers.
  assert_eq!(
    prefix,
    format!(
      "{}\n\n{}\n\n{}",
      render_layer(CORE_LAYER, HarnessMemory::Harness).trim(),
      render_layer(USAGE_LAYER, HarnessMemory::Harness).trim(),
      render_layer(OPINIONATED_LAYER, HarnessMemory::Harness).trim()
    )
  );
}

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

/// Main in the `main-worker` shape (the user's approved design) routes
/// each message to its worker by tool choice instead of doing the work;
/// every other root does the user's tasks itself.
#[test]
fn main_routes_each_message_to_its_worker() {
  let root = crate::memory::memory_system_layer();
  let main = crate::memory::main_system_layer();
  assert!(root.contains("Do the user's tasks yourself"));
  assert!(!main.contains("Do the user's tasks yourself"));
  for route in [
    "worker_status",
    "worker_forward with\n  kind \"context\"",
    "worker_forward with kind \"redirect\"",
    "new work: worker_assign",
    "never run long work yourself",
  ] {
    assert!(main.contains(route), "{route:?}");
    assert!(!root.contains(route), "{route:?}");
  }
}

/// Main's worker runs on a chat of its own, as a top-level session
/// does: its layer opens as a session's own chat, never as a subagent
/// handed main's view, and carries the worker doctrine.
#[test]
fn the_worker_layer_is_its_own_chat_with_the_doctrine() {
  let root = crate::memory::memory_system_layer();
  let worker = crate::memory::worker_system_layer();
  let opening = root.split("\n\n").next().expect("an opening");
  assert!(worker.starts_with(opening));
  assert!(!worker.contains("You are a subagent"));
  assert!(!worker.contains("Your first message holds the view"));
  assert!(worker.contains("You are the worker: main talks with the user"));
  assert!(!root.contains("You are the worker"));
}
