use eukhe_ai::models::Models;
use eukhe_types::pi_ai::{Modality, Model};

use crate::providers::models::roles::{RoleModel, RoleSource};

// The dispatcher's fixed shape: an owned routed model, not boxed (matching
// the repo's by-value unions of model payloads).
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum ImageRoute {
  None,
  Route(Model),
  Refuse(String),
}

fn takes_image_input(model: &Model) -> bool {
  model.input.contains(&Modality::Image)
}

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
  let (setting, fix) = match image_model.source {
        RoleSource::Own => ("imageModel", "Fix the imageModel setting (settings.json) or authenticate the provider, then resend the message."),
        RoleSource::All => ("modelRoles.all", "Set imageModel to an image-capable model (\"provider/model-id\" or a bare id), change modelRoles.all, or authenticate the provider, then resend the message."),
        RoleSource::Default => {
            return ImageRoute::Refuse(
                crate::providers::models::image_model_routing::ImageModelRoutingError::ImageModelRequired {
                    session_model: super::failover::model_reference(model),
                }
                .to_string(),
            )
        }
    };
  let reference = image_model.selector.as_deref().unwrap_or_default();
  let catalog = models.get_models(None);
  if let Some(routed) = crate::providers::models::resolver::exact_reference(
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
