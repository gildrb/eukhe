use eukhe_ai::models::Models;
use eukhe_types::pi_ai::{Modality, Model};

use crate::models::roles::{RoleModel, RoleSource};

/// The image-routing decision for one dispatched request: serve on the
/// session model, serve on a routed image model, or fail the turn with the
/// user-visible refusal.
// The dispatcher's fixed shape: an owned routed model, not boxed (matching
// the repo's by-value unions of model payloads).
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum ImageRoute {
  /// Serve on the session model as-is.
  None,
  /// Serve on this model instead.
  Route(Model),
  /// Fail the turn with this user-visible refusal.
  Refuse(String),
}

/// Whether the model takes image input (TS `model.input.includes("image")`).
fn takes_image_input(model: &Model) -> bool {
  model.input.contains(&Modality::Image)
}

/// Resolve the routing decision for one dispatched request: the image
/// role's model (`image_model`, read only for an image turn on a model
/// without image input; a bare model id or `provider/model-id`) when the
/// serving model has no image input and the request's context attaches
/// image blocks; [`ImageRoute::None`] when the serving model accepts
/// images or the request carries none; the actionable refusal when the
/// turn cannot be served honestly (a text-only serving model would
/// otherwise downgrade the images to an "(image omitted)" placeholder).
pub(crate) fn resolve(
  context_has_images: bool,
  model: &Model,
  image_model: impl FnOnce() -> RoleModel,
  models: &Models,
) -> ImageRoute {
  if !context_has_images || takes_image_input(model) {
    return ImageRoute::None;
  }
  let image_model = image_model();
  // TS `formatImageModelUnusableMessage` names the setting the role came from.
  let (setting, fix) = match image_model.source {
        RoleSource::Own => ("imageModel", "Fix the imageModel setting (settings.json) or authenticate the provider, then resend the message."),
        RoleSource::All => ("modelRoles.all", "Set imageModel to an image-capable model (\"provider/model-id\" or a bare id), change modelRoles.all, or authenticate the provider, then resend the message."),
        RoleSource::Default => {
            return ImageRoute::Refuse(
                crate::models::image_model_routing::ImageModelRoutingError::ImageModelRequired {
                    session_model: super::failover::model_reference(model),
                }
                .to_string(),
            )
        }
    };
  let reference = image_model.selector.as_deref().unwrap_or_default();
  let catalog = models.get_models(None);
  if let Some(routed) = crate::models::resolver::exact_reference(
    reference,
    &catalog.iter(),
    |model| (model.provider.as_str(), model.id.as_ref()),
    |_, _, _| None,
  )
  .filter(|model| takes_image_input(model))
  {
    ImageRoute::Route(routed.clone())
  } else {
    ImageRoute::Refuse(format!(
      "{setting} \"{reference}\" could not be resolved to an available, image-capable, authenticated model.\n\n{fix}"
  ))
  }
}

#[cfg(test)]
#[path = "image_route_tests.rs"]
mod tests;
