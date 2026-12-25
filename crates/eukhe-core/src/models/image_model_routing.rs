use eukhe_ai::models::registry_clamp_thinking_level;
use eukhe_ai::quirks::supports_service_tier;
use eukhe_types::ai::ServiceTier;

use super::resolver::{find_exact_model_reference_match, model_reference};
use eukhe_types::ai::{Model, ModelInput, ModelThinkingLevel};

/// The model serving a routed image turn, with the session's per-request
/// fields clamped to what it supports (TS `AgentModelOverride`'s fields).
#[derive(Debug, Clone, PartialEq)]
pub struct ResolvedImageModel {
  pub model: Model,
  /// Session thinking level clamped to the routed model's vocabulary.
  pub thinking_level: ModelThinkingLevel,
  /// Session service tier clamped for the routed model (a `priority`
  /// request on a model without fast mode serves `default`).
  pub service_tier: Option<ServiceTier>,
}

/// Whether the model takes image input (TS `model.input.includes("image")`).
fn takes_image_input(model: &Model) -> bool {
  model.input.contains(&ModelInput::Image)
}

/// Why an image-attaching turn cannot be served honestly (TS
/// `formatImageModelRequiredMessage`, `formatImageModelUnusableMessage`).
/// Each message names the model, the setting, and the alternatives so the
/// user can act immediately.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ImageModelRoutingError {
  /// The session model cannot serve the attached images and no image
  /// model is configured. `session_model` is `provider/model-id`.
  #[error(
        "This turn attaches images, but the selected model ({session_model}) does not accept image input.\n\nPick one:\n- Switch the session model to an image-capable one with /model, or\n- Set imageModel in settings.json to an image-capable model (\"provider/model-id\" or a bare id), e.g. \"anthropic/claude-sonnet-4-5\"\n\nThen resend the message. Without it the request would silently drop the images."
    )]
  ImageModelRequired { session_model: String },
  /// The configured `imageModel` could not be resolved to an available,
  /// image-capable, authenticated model.
  #[error(
        "imageModel \"{reference}\" could not be resolved to an available, image-capable, authenticated model.\n\nFix the imageModel setting (settings.json) or authenticate the provider, then resend the message."
    )]
  ImageModelUnusable { reference: String },
}

/// Session state the routing decision needs when a turn batch commits (TS
/// `ImageModelRoutingInputs`).
pub struct ImageModelRoutingInputs<'a> {
  /// Model selected for the session; the routed turns carry images it
  /// cannot see.
  pub session_model: &'a Model,
  /// Session thinking level; clamped to what the routed model supports.
  pub thinking_level: ModelThinkingLevel,
  /// Session service tier; clamped to what the routed model supports.
  pub service_tier: Option<ServiceTier>,
  /// `settings.imageModel` reference ("provider/model-id" or a bare id).
  pub image_model_reference: Option<&'a str>,
  /// Registry models the reference may resolve to (available: the
  /// reference must resolve AND be authenticated).
  pub available_models: &'a [Model],
  /// Whether the registry has working credentials for a model.
  pub has_configured_auth: &'a dyn Fn(&Model) -> bool,
  /// `settings.images.blockImages`: no image reaches any provider, so no
  /// turn routes.
  pub block_images: bool,
}

/// Resolve the model that serves turns attaching images: the configured
/// image model when the session model has no image input, `None` when the
/// session model serves them natively (or images are blocked globally).
/// Returns the actionable refusal when the turn cannot be served honestly:
/// a text-only session model would otherwise downgrade the images to an
/// "(image omitted)" placeholder (TS `resolveImageModelOverride`).
///
/// # Errors
///
/// Returns the actionable refusal when the turn cannot be served honestly
/// (a text-only session model with no usable image model).
pub fn resolve_image_model_override(
  inputs: &ImageModelRoutingInputs<'_>,
) -> Result<Option<ResolvedImageModel>, ImageModelRoutingError> {
  let session_model = inputs.session_model;
  if takes_image_input(session_model) || inputs.block_images {
    return Ok(None);
  }
  let Some(reference) = inputs.image_model_reference else {
    return Err(ImageModelRoutingError::ImageModelRequired {
      session_model: model_reference(session_model),
    });
  };
  let Some(image_model) = find_exact_model_reference_match(reference, inputs.available_models)
    .filter(|model| takes_image_input(model) && (inputs.has_configured_auth)(model))
  else {
    return Err(::core::convert::Into::into(
      ImageModelRoutingError::ImageModelUnusable {
        reference: reference.to_owned(),
      },
    ));
  };
  Ok(Some(ResolvedImageModel {
    model: image_model.clone(),
    thinking_level: registry_clamp_thinking_level(image_model, inputs.thinking_level),
    service_tier: match inputs.service_tier {
      Some(ServiceTier::Priority)
        if !supports_service_tier(image_model.into(), ServiceTier::Priority) =>
      {
        Some(ServiceTier::Default)
      }
      other => other,
    },
  }))
}

#[cfg(test)]
#[path = "image_model_routing_tests.rs"]
mod tests;
