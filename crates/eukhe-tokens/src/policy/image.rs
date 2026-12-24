use super::ModelRef;
use super::cascade::{ModelSelector, Selector, Target, resolve_axis};
use super::revision::RevisionTerm::{AtLeast, AtMost, Below, Equal};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ImageSize {
  pub width: u32,
  pub height: u32,
}

impl ImageSize {
  pub(super) fn nonempty(self) -> Option<Self> {
    (self.width > 0 && self.height > 0).then_some(self)
  }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ImageDetail {
  Auto,
  Low,
  High,
  Original,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct PatchSizing {
  pub max_edge: u32,
  pub patch_budget: Option<u32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AutoLevel {
  High,
  Original,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ImageTokenization {
  OpenAiPatch {
    multiplier: f64,
    low: PatchSizing,
    high: PatchSizing,
    original: PatchSizing,
    auto: AutoLevel,
    verified: bool,
  },
  AnthropicPatch {
    max_edge: u32,
    max_tokens: u32,
    verified: bool,
  },
  DeepSeekPatch {
    patch_size: u32,
    downsample: u32,
    max_tokens: u32,
    min_pixels: u32,
    verified: bool,
  },
  Fixed {
    tokens: u32,
    verified: bool,
  },
}

const fn sizing(max_edge: u32) -> PatchSizing {
  PatchSizing {
    max_edge,
    patch_budget: None,
  }
}

const fn budgeted(max_edge: u32, patch_budget: u32) -> PatchSizing {
  PatchSizing {
    max_edge,
    patch_budget: Some(patch_budget),
  }
}

const fn anthropic(max_edge: u32, max_tokens: u32, verified: bool) -> ImageTokenization {
  ImageTokenization::AnthropicPatch {
    max_edge,
    max_tokens,
    verified,
  }
}

const CLAUDE_STANDARD: ImageTokenization = anthropic(1568, 1568, false);
const CLAUDE_STANDARD_VERIFIED: ImageTokenization = anthropic(1568, 1568, true);

const GPT_5_5: ImageTokenization = gpt_patch(budgeted(6000, 10_000), false);

const fn gpt_patch(original: PatchSizing, verified: bool) -> ImageTokenization {
  ImageTokenization::OpenAiPatch {
    multiplier: 1.2,
    low: sizing(512),
    high: budgeted(2048, 2500),
    original,
    auto: AutoLevel::Original,
    verified,
  }
}

const DEEPSEEK_V4_1_FLASH: ImageTokenization = ImageTokenization::DeepSeekPatch {
  patch_size: 14,
  downsample: 3,
  max_tokens: 1024,
  min_pixels: 295_936,
  verified: true,
};

const OPENAI_WIRES: &[&str] = &[
  "openai-completions",
  "openai-responses",
  "openai-codex-responses",
  "azure-openai-responses",
];

static RULES: &[(Selector, ImageTokenization)] = &[
  (
    Selector {
      class: Some("anthropic"),
      ..Selector::ANY
    },
    anthropic(2576, 4784, true),
  ),
  (
    Selector {
      class: Some("anthropic"),
      family: Some("opus"),
      revision: Some(&[Below([4, 7, 0])]),
      ..Selector::ANY
    },
    CLAUDE_STANDARD,
  ),
  (
    Selector {
      class: Some("anthropic"),
      family: Some("opus"),
      revision: Some(&[AtLeast([10, 0, 0]), Below([47, 0, 0])]),
      ..Selector::ANY
    },
    CLAUDE_STANDARD,
  ),
  (
    Selector {
      class: Some("anthropic"),
      family: Some("sonnet"),
      revision: Some(&[Below([4, 6, 0])]),
      ..Selector::ANY
    },
    CLAUDE_STANDARD,
  ),
  (
    Selector {
      class: Some("anthropic"),
      family: Some("sonnet"),
      revision: Some(&[AtLeast([4, 6, 0]), Below([4, 7, 0])]),
      ..Selector::ANY
    },
    CLAUDE_STANDARD_VERIFIED,
  ),
  (
    Selector {
      class: Some("anthropic"),
      family: Some("sonnet"),
      revision: Some(&[AtLeast([10, 0, 0]), Below([46, 0, 0])]),
      ..Selector::ANY
    },
    CLAUDE_STANDARD,
  ),
  (
    Selector {
      class: Some("anthropic"),
      family: Some("sonnet"),
      revision: Some(&[AtLeast([46, 0, 0]), Below([47, 0, 0])]),
      ..Selector::ANY
    },
    CLAUDE_STANDARD_VERIFIED,
  ),
  (
    Selector {
      class: Some("anthropic"),
      family: Some("haiku"),
      revision: Some(&[Below([4, 7, 0])]),
      ..Selector::ANY
    },
    CLAUDE_STANDARD,
  ),
  (
    Selector {
      class: Some("anthropic"),
      family: Some("haiku"),
      revision: Some(&[AtLeast([10, 0, 0]), Below([47, 0, 0])]),
      ..Selector::ANY
    },
    CLAUDE_STANDARD,
  ),
  (
    Selector {
      class: Some("deepseek"),
      family: Some("flash"),
      revision: Some(&[AtLeast([4, 1, 0]), Below([4, 2, 0])]),
      ..Selector::ANY
    },
    DEEPSEEK_V4_1_FLASH,
  ),
  (
    Selector {
      class: Some("deepseek"),
      providers: Some(&["deepseek"]),
      model: Some(ModelSelector::Exact("deepseek-v4-flash-vision-exp")),
      ..Selector::ANY
    },
    DEEPSEEK_V4_1_FLASH,
  ),
  (
    Selector {
      class: Some("gemini"),
      revision: Some(&[AtLeast([3, 0, 0])]),
      ..Selector::ANY
    },
    ImageTokenization::Fixed {
      tokens: 1120,
      verified: false,
    },
  ),
  (
    Selector {
      class: Some("openai"),
      revision: Some(&[AtLeast([5, 6, 0]), Below([6, 2, 0])]),
      ..Selector::ANY
    },
    gpt_patch(sizing(65_535), true),
  ),
  (
    Selector {
      class: Some("openai"),
      revision: Some(&[AtLeast([6, 2, 0]), Below([10, 0, 0])]),
      ..Selector::ANY
    },
    gpt_patch(sizing(65_535), false),
  ),
  (
    Selector {
      class: Some("openai"),
      revision: Some(&[Equal([5, 5, 0])]),
      ..Selector::ANY
    },
    gpt_patch(budgeted(6000, 10_000), true),
  ),
  (
    Selector {
      class: Some("openai"),
      revision: Some(&[Equal([5, 4, 0])]),
      ..Selector::ANY
    },
    ImageTokenization::OpenAiPatch {
      multiplier: 1.2,
      low: budgeted(2048, 6144),
      high: budgeted(2048, 2500),
      original: budgeted(6000, 10_000),
      auto: AutoLevel::High,
      verified: false,
    },
  ),
  (
    Selector {
      class: Some("openai"),
      revision: Some(&[AtLeast([5, 2, 0]), Below([5, 4, 0])]),
      ..Selector::ANY
    },
    ImageTokenization::OpenAiPatch {
      multiplier: 1.2,
      low: budgeted(2048, 6144),
      high: budgeted(2048, 6144),
      original: budgeted(2048, 6144),
      auto: AutoLevel::High,
      verified: false,
    },
  ),
  (
    Selector {
      class: Some("openai"),
      model: Some(ModelSelector::Glob("*gpt-6-astra*")),
      ..Selector::ANY
    },
    ImageTokenization::OpenAiPatch {
      multiplier: 1.2,
      low: sizing(512),
      high: budgeted(65_535, 2500),
      original: sizing(65_535),
      auto: AutoLevel::Original,
      verified: true,
    },
  ),
  (
    Selector {
      class: Some("xai"),
      family: Some("grok"),
      revision: Some(&[AtLeast([4, 6, 0]), AtMost([4, 20, 0])]),
      ..Selector::ANY
    },
    ImageTokenization::OpenAiPatch {
      multiplier: 1.017,
      low: budgeted(65_535, 2401),
      high: budgeted(65_535, 2401),
      original: budgeted(65_535, 2401),
      auto: AutoLevel::Original,
      verified: true,
    },
  ),
  (
    Selector {
      class: Some("gemini"),
      providers: Some(&["google-antigravity"]),
      priority: 1,
      ..Selector::ANY
    },
    ImageTokenization::Fixed {
      tokens: 1089,
      verified: true,
    },
  ),
  (
    Selector {
      apis: Some(OPENAI_WIRES),
      priority: -1,
      ..Selector::ANY
    },
    GPT_5_5,
  ),
  (
    Selector {
      apis: Some(&["google-generative-ai", "google-gemini-cli", "google-vertex"]),
      priority: -1,
      ..Selector::ANY
    },
    ImageTokenization::Fixed {
      tokens: 1120,
      verified: false,
    },
  ),
  (
    Selector {
      apis: Some(&[
        "anthropic-messages",
        "bedrock-converse-stream",
        "openrouter",
        "ollama-chat",
        "cursor-agent",
        "factory-droid-agent",
        "gitlab-duo-agent",
        "devin-agent",
        "apple-foundation-models",
      ]),
      priority: -1,
      ..Selector::ANY
    },
    anthropic(2576, 4784, false),
  ),
];

#[must_use]
pub fn resolve_image_tokenization(model: ModelRef<'_>) -> Option<ImageTokenization> {
  image_rule(&Target::new(model))
}

pub(super) fn image_rule(target: &Target<'_>) -> Option<ImageTokenization> {
  resolve_axis(RULES, target).copied()
}

fn fit_long_edge(width: f64, height: f64, max_edge: f64) -> (f64, f64) {
  let longest = width.max(height);
  if longest <= max_edge {
    return (width, height);
  }
  let scale = max_edge / longest;
  (
    (width * scale).round().max(1.0),
    (height * scale).round().max(1.0),
  )
}

const OPENAI_PATCH_PX: f64 = 32.0;

fn openai_patches(size: ImageSize, level: PatchSizing) -> f64 {
  let (width, height) = fit_long_edge(
    f64::from(size.width),
    f64::from(size.height),
    f64::from(level.max_edge),
  );
  let patches = (width / OPENAI_PATCH_PX).ceil() * (height / OPENAI_PATCH_PX).ceil();
  let Some(budget) = level.patch_budget.map(f64::from) else {
    return patches;
  };
  if patches <= budget {
    return patches;
  }
  let shrink = ((OPENAI_PATCH_PX * OPENAI_PATCH_PX * budget) / (width * height)).sqrt();
  let scaled_w = (width * shrink) / OPENAI_PATCH_PX;
  let scaled_h = (height * shrink) / OPENAI_PATCH_PX;
  let adjusted = shrink * (scaled_w.floor() / scaled_w).min(scaled_h.floor() / scaled_h);
  let resized_w = (width * adjusted).floor();
  let resized_h = (height * adjusted).floor();
  if resized_w <= 0.0 || resized_h <= 0.0 {
    return budget;
  }
  budget.min((resized_w / OPENAI_PATCH_PX).ceil() * (resized_h / OPENAI_PATCH_PX).ceil())
}

const ANTHROPIC_PATCH_PX: f64 = 28.0;

fn anthropic_tokens(size: ImageSize, max_edge: u32, max_tokens: u32) -> f64 {
  let (max_edge, max_tokens) = (f64::from(max_edge), f64::from(max_tokens));
  let long = f64::from(size.width.max(size.height));
  let short_side = f64::from(size.width.min(size.height));
  let aspect = long / short_side;
  let patches = |l: f64, s: f64| (l / ANTHROPIC_PATCH_PX).ceil() * (s / ANTHROPIC_PATCH_PX).ceil();
  let fits = |l: f64, s: f64| {
    (l / ANTHROPIC_PATCH_PX).ceil() * ANTHROPIC_PATCH_PX <= max_edge && patches(l, s) <= max_tokens
  };
  let short = |l: f64| (l / aspect).round_ties_even().max(1.0);
  if fits(long, short_side) {
    return patches(long, short_side);
  }
  let mut lo = 1.0;
  let mut hi = long;
  while lo + 1.0 < hi {
    let mid = f64::midpoint(lo, hi).floor();
    if fits(mid, short(mid)) {
      lo = mid;
    } else {
      hi = mid;
    }
  }
  patches(lo, short(lo))
}

fn deepseek_tokens(
  size: ImageSize,
  patch_size: u32,
  downsample: u32,
  max_tokens: u32,
  min_pixels: u32,
) -> f64 {
  let patch_size = f64::from(patch_size);
  let downsample = f64::from(downsample);
  let max_tokens = f64::from(max_tokens);
  let min_pixels = f64::from(min_pixels);
  let cell = patch_size * downsample;
  let span_tokens = |height: f64, width: f64| {
    let rows = ((height / patch_size).floor() / downsample).ceil();
    let cols = ((width / patch_size).floor() / downsample).ceil();
    rows * (cols + 1.0) + 2.0
  };
  let mut width = f64::from(size.width);
  let mut height = f64::from(size.height);
  if width * height < min_pixels {
    let scale = (min_pixels / (width * height)).sqrt();
    width = (width * scale).trunc();
    height = (height * scale).trunc();
  }
  let tokens = span_tokens(
    (height / patch_size).ceil() * patch_size,
    (width / patch_size).ceil() * patch_size,
  );
  if tokens <= max_tokens {
    return tokens;
  }
  let aspect = height / width;
  let max_cols = ((max_tokens - 2.0) / aspect + 0.25).sqrt() - 0.5;
  let max_rows = max_cols * aspect;
  if max_cols < 1.0 {
    return span_tokens(((max_tokens - 2.0) / 2.0).floor() * cell, cell);
  }
  if max_rows < 1.0 {
    return span_tokens(cell, (max_tokens - 3.0) * cell);
  }
  let beta = ((max_cols.floor() * cell) / width).min((max_rows.floor() * cell) / height);
  span_tokens(
    ((height * beta) / patch_size).floor() * patch_size,
    ((width * beta) / patch_size).floor() * patch_size,
  )
}

#[must_use]
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // whole, non-negative token counts far below 2^53
pub fn image_tokens(rule: &ImageTokenization, size: ImageSize, detail: Option<ImageDetail>) -> u64 {
  let tokens = match *rule {
    ImageTokenization::Fixed { tokens, .. } => f64::from(tokens),
    ImageTokenization::OpenAiPatch {
      multiplier,
      low,
      high,
      original,
      auto,
      ..
    } => {
      let level = match (detail, auto) {
        (Some(ImageDetail::Low), _) => low,
        (Some(ImageDetail::High), _) | (Some(ImageDetail::Auto) | None, AutoLevel::High) => high,
        (Some(ImageDetail::Original), _)
        | (Some(ImageDetail::Auto) | None, AutoLevel::Original) => original,
      };
      (openai_patches(size, level) * multiplier).ceil()
    }
    ImageTokenization::AnthropicPatch {
      max_edge,
      max_tokens,
      ..
    } => anthropic_tokens(size, max_edge, max_tokens),
    ImageTokenization::DeepSeekPatch {
      patch_size,
      downsample,
      max_tokens,
      min_pixels,
      ..
    } => deepseek_tokens(size, patch_size, downsample, max_tokens, min_pixels),
  };
  tokens as u64
}

const UNKNOWN_SIZE: ImageSize = ImageSize {
  width: 65_535,
  height: 65_535,
};

#[must_use]
pub fn billed_image_tokens(
  size: Option<ImageSize>,
  detail: Option<ImageDetail>,
  rule: Option<&ImageTokenization>,
) -> u64 {
  let size = size.and_then(ImageSize::nonempty).unwrap_or(UNKNOWN_SIZE);
  image_tokens(rule.unwrap_or(&GPT_5_5), size, detail)
}

#[cfg(test)]
#[path = "image_tests.rs"]
mod tests;
