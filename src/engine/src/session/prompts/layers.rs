use crate::orchestration::refinement::HarnessMemory;

pub const CORE_LAYER: &str = include_str!("layers/core.md");
pub const USAGE_LAYER: &str = include_str!("layers/usage.md");
pub const OPINIONATED_LAYER: &str = include_str!("layers/opinionated.md");
pub const CRITICAL_LAYER: &str = include_str!("layers/critical.md");

const HARNESS_MEMORY_OPEN: &str = "<!-- eukhe:harness-memory -->";
const HARNESS_MEMORY_CLOSE: &str = "<!-- /eukhe:harness-memory -->";
const CHAT_MEMORY_OPEN: &str = "<!-- eukhe:chat-memory -->";
const CHAT_MEMORY_CLOSE: &str = "<!-- /eukhe:chat-memory -->";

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

#[must_use]
pub fn constant_layers(memory: HarnessMemory) -> [(&'static str, String); 3] {
  rendered_prefix(memory).map(|(layer, text)| (layer.name, text))
}

#[must_use]
pub fn static_prefix(memory: HarnessMemory) -> String {
  constant_layers(memory)
    .map(|(_name, text)| text)
    .join("\n\n")
}

#[cfg(test)]
#[path = "layers_tests.rs"]
mod tests;
