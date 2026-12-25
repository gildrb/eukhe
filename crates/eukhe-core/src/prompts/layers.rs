use crate::refinement::HarnessMemory;

/// The core harness layer (file `layers/core.md`).
pub const CORE_LAYER: &str = include_str!("layers/core.md");
/// The mandatory usage layer (file `layers/usage.md`).
pub const USAGE_LAYER: &str = include_str!("layers/usage.md");
/// The opinionated guidelines layer (file `layers/opinionated.md`).
pub const OPINIONATED_LAYER: &str = include_str!("layers/opinionated.md");
/// The closing `<critical>` block (file `layers/critical.md`).
pub const CRITICAL_LAYER: &str = include_str!("layers/critical.md");

const HARNESS_MEMORY_OPEN: &str = "<!-- eukhe:harness-memory -->";
const HARNESS_MEMORY_CLOSE: &str = "<!-- /eukhe:harness-memory -->";
const CHAT_MEMORY_OPEN: &str = "<!-- eukhe:chat-memory -->";
const CHAT_MEMORY_CLOSE: &str = "<!-- /eukhe:chat-memory -->";

/// Render a layer file for a session's memory: keep the unmarked lines and
/// the blocks for `memory`, drop the other memory's blocks and every marker
/// line (see the module docs).
#[must_use]
pub fn render_layer(layer: &str, memory: HarnessMemory) -> String {
  let mut rendered = String::with_capacity(layer.len());
  let mut block: Option<HarnessMemory> = None;
  for line in layer.split_inclusive('\n') {
    match line.trim_end() {
      HARNESS_MEMORY_OPEN => block = Some(HarnessMemory::Harness),
      CHAT_MEMORY_OPEN => block = Some(HarnessMemory::Chat),
      HARNESS_MEMORY_CLOSE | CHAT_MEMORY_CLOSE => block = None,
      _text_line => {
        if block.is_none_or(|only| only == memory) {
          rendered.push_str(line);
        }
      }
    }
  }
  rendered
}

#[derive(Clone, Copy)]
pub(super) struct Layer {
  pub name: &'static str,
  pub source: &'static str,
}

const PREFIX: [(Layer, &str); 3] = [
  (
    Layer {
      name: "core",
      source: "prompts/layers/core.md",
    },
    CORE_LAYER,
  ),
  (
    Layer {
      name: "usage",
      source: "prompts/layers/usage.md",
    },
    USAGE_LAYER,
  ),
  (
    Layer {
      name: "opinionated",
      source: "prompts/layers/opinionated.md",
    },
    OPINIONATED_LAYER,
  ),
];

pub(super) const CRITICAL: Layer = Layer {
  name: "critical",
  source: "prompts/layers/critical.md",
};
pub(super) const MODEL_PROMPTS: Layer = Layer {
  name: "model-prompts",
  source: "prompts/layers/model_prompts.toml",
};

pub(super) fn rendered_prefix(memory: HarnessMemory) -> [(Layer, String); 3] {
  PREFIX.map(|(layer, text)| (layer, render_layer(text, memory).trim().to_string()))
}

/// The three constant layers (core, usage, opinionated) rendered for
/// `memory` and trimmed, with their names, in assembly order.
#[must_use]
pub fn constant_layers(memory: HarnessMemory) -> [(&'static str, String); 3] {
  rendered_prefix(memory).map(|(layer, text)| (layer.name, text))
}

/// The cache-stable layered prefix for `memory` without per-model
/// additions: the three constant layers rendered for `memory`, joined with
/// blank lines. A chat-memory session's prompt puts its memory layer in
/// front of it; everything after is session-specific.
#[must_use]
pub fn static_prefix(memory: HarnessMemory) -> String {
  constant_layers(memory)
    .map(|(_name, text)| text)
    .join("\n\n")
}

#[cfg(test)]
#[path = "layers_tests.rs"]
mod tests;
