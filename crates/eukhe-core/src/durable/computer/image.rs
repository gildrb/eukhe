use std::num::NonZeroU32;

use eukhe_desktop::ImageCaps;
use eukhe_tokens::{resolve_image_tokenization, AutoLevel, ImageTokenization, ModelRef};
use eukhe_types::pi_ai::{Modality, Model};

/// The longest side of any screenshot: the `read` tool's image limit, so
/// one screenshot costs what one attached image does.
const CEILING: u32 = 1568;

/// Pixels per visual token of each patch tokenizer.
const ANTHROPIC_PATCH_PIXELS: u64 = 28 * 28;
const OPENAI_PATCH_PIXELS: u64 = 32 * 32;

/// Whether and how large a screenshot the model gets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Vision {
  /// Scaled into `caps`; a PNG whose base64 is longer than `max_base64`
  /// is not attached.
  Sees {
    caps: ImageCaps,
    max_base64: Option<u64>,
  },
  Blind(Blind),
}

/// Why the model gets no screenshot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Blind {
  /// The model does not take images (or is unknown).
  TextOnly,
  /// `images.blockImages` is on.
  Blocked,
}

impl Blind {
  pub(super) fn note(self) -> &'static str {
    match self {
      Self::TextOnly => "No screenshot: this model cannot see images; the tree is the view.",
      Self::Blocked => "No screenshot: the user blocks images (`images.blockImages`).",
    }
  }
}

/// Whether images reach the model at all.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Images {
  Allowed,
  Blocked,
}

/// What `model` sees of a window.
pub(super) fn vision(model: Option<&Model>, images: Images) -> Vision {
  match (model, images) {
    (_, Images::Blocked) => Vision::Blind(Blind::Blocked),
    (Some(model), Images::Allowed) if model.input.contains(&Modality::Image) => Vision::Sees {
      caps: caps(model),
      max_base64: model
        .input_limits
        .as_ref()
        .and_then(|limits| limits.images.as_ref())
        .and_then(|images| images.resize.as_ref())
        .and_then(|resize| resize.max_bytes),
    },
    (Some(_) | None, Images::Allowed) => Vision::Blind(Blind::TextOnly),
  }
}

/// The base64 length of `bytes` bytes.
pub(super) fn base64_len(bytes: usize) -> u64 {
  u64::try_from(bytes.div_ceil(3)).map_or(u64::MAX, |groups| groups.saturating_mul(4))
}

/// The longest edge and the pixel area the model's provider keeps as is.
fn native(model: &Model) -> (u32, Option<u64>) {
  let rule = resolve_image_tokenization(ModelRef {
    id: &model.id,
    provider: model.provider.as_str(),
    api: model.api.as_str(),
  });
  match rule {
    Some(ImageTokenization::AnthropicPatch {
      max_edge,
      max_tokens,
      ..
    }) => (
      max_edge,
      Some(u64::from(max_tokens) * ANTHROPIC_PATCH_PIXELS),
    ),
    Some(ImageTokenization::OpenAiPatch {
      high,
      original,
      auto,
      ..
    }) => {
      // No `detail` is sent: the provider sizes like `auto`.
      let level = match auto {
        AutoLevel::High => high,
        AutoLevel::Original => original,
      };
      (
        level.max_edge,
        level
          .patch_budget
          .map(|patches| u64::from(patches) * OPENAI_PATCH_PIXELS),
      )
    }
    Some(ImageTokenization::DeepSeekPatch {
      patch_size,
      downsample,
      max_tokens,
      ..
    }) => {
      let token = u64::from(patch_size) * u64::from(downsample);
      (CEILING, Some(u64::from(max_tokens) * token * token))
    }
    Some(ImageTokenization::Fixed { .. }) | None => (CEILING, None),
  }
}

/// The 16:10 box of `area` pixels: any image that fits it has at most
/// that area.
fn area_box(area: u64) -> (u64, u64) {
  ((area * 16 / 10).isqrt(), (area * 10 / 16).isqrt())
}

fn nonzero(pixels: u64) -> NonZeroU32 {
  u32::try_from(pixels)
    .ok()
    .and_then(NonZeroU32::new)
    .unwrap_or(NonZeroU32::MIN)
}

/// The screenshot frame of `model`: its provider's native edge and area,
/// at most [`CEILING`], within the model's resize limits.
fn caps(model: &Model) -> ImageCaps {
  let (edge, area) = native(model);
  let edge = u64::from(edge.min(CEILING));
  let (width, height) = area.map_or((edge, edge), area_box);
  let resize = model
    .input_limits
    .as_ref()
    .and_then(|limits| limits.images.as_ref())
    .and_then(|images| images.resize.as_ref());
  let limit = |side: u64, max: Option<u64>| max.map_or(side, |max| side.min(max));
  ImageCaps {
    max_width: nonzero(limit(
      width.min(edge),
      resize.and_then(|resize| resize.max_width),
    )),
    max_height: nonzero(limit(
      height.min(edge),
      resize.and_then(|resize| resize.max_height),
    )),
  }
}

#[cfg(test)]
#[path = "image_tests.rs"]
mod tests;
