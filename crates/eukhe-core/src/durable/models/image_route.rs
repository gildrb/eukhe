use eukhe_ai::models::Models;
use eukhe_types::pi_ai::{Modality, Model};

use crate::models::roles::{RoleModel, RoleSource};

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
                crate::models::image_model_routing::ImageModelRoutingError::ImageModelRequired {
                    session_model: super::failover::model_reference(model),
                }
                .to_string(),
            )
        }
    };
  let reference = image_model.selector.as_deref().unwrap_or_default();
  let catalog = models.get_models(None);
  match crate::models::resolver::exact_reference(
        reference,
        &catalog.iter(),
        |model| (model.provider.as_str(), model.id.as_ref()),
        |_, _, _| None,
    )
    .filter(|model| takes_image_input(model))
    {
        Some(routed) => ImageRoute::Route(routed.clone()),
        None => ImageRoute::Refuse(format!(
            "{setting} \"{reference}\" could not be resolved to an available, image-capable, authenticated model.\n\n{fix}"
        )),
    }
}

#[cfg(test)]
mod tests {
  use eukhe_ai::models::{create_models, CreateModelsOptions};
  use eukhe_ai::providers::faux::{
    faux_provider, FauxModelDefinition, RegisterFauxProviderOptions,
  };
  use eukhe_types::pi_ai::Modality;

  use super::*;

  fn models() -> (Models, Model, Model) {
    let faux = faux_provider(RegisterFauxProviderOptions {
      models: Some(vec![
        FauxModelDefinition {
          input: Some(vec![Modality::Text]),
          ..FauxModelDefinition::new("text-only")
        },
        FauxModelDefinition {
          input: Some(vec![Modality::Text, Modality::Image]),
          ..FauxModelDefinition::new("vision")
        },
      ]),
      ..RegisterFauxProviderOptions::default()
    });
    let models = create_models(CreateModelsOptions::default());
    models.set_provider(faux.provider.clone());
    let text = faux.get_model_by_id("text-only").unwrap();
    let vision = faux.get_model_by_id("vision").unwrap();
    (models, text, vision)
  }

  fn image_role(source: RoleSource, selector: Option<&str>) -> impl FnOnce() -> RoleModel {
    let selector = selector.map(str::to_owned);
    move || RoleModel {
      role: eukhe_types::model_roles::ModelRole::Image,
      source,
      selector,
    }
  }

  fn own(selector: &str) -> impl FnOnce() -> RoleModel {
    image_role(RoleSource::Own, Some(selector))
  }

  #[test]
  fn routes_image_turns_to_image_model() {
    let (models, text, vision) = models();
    assert_eq!(
      resolve(true, &text, own("vision"), &models),
      ImageRoute::Route(vision)
    );
    assert!(matches!(
      resolve(true, &text, own("faux/vision"), &models),
      ImageRoute::Route(_)
    ));
  }

  #[test]
  fn vision_session_model_serves_image_turns() {
    let (models, _text, vision) = models();
    assert_eq!(
      resolve(true, &vision, own("vision"), &models),
      ImageRoute::None
    );
  }

  #[test]
  fn no_routing_without_images() {
    let (models, text, _vision) = models();
    assert_eq!(
      resolve(false, &text, own("vision"), &models),
      ImageRoute::None
    );
  }

  #[test]
  fn refuses_without_image_model() {
    let (models, text, _vision) = models();
    let ImageRoute::Refuse(error) =
      resolve(true, &text, image_role(RoleSource::Default, None), &models)
    else {
      panic!("expected refusal");
    };
    assert!(
            error.contains("This turn attaches images, but the selected model (faux/text-only) does not accept image input."),
            "{error}"
        );
    assert!(error.contains("Set imageModel in settings.json"), "{error}");
  }

  #[test]
  fn refuses_unusable_reference() {
    let (models, text, _vision) = models();
    let ImageRoute::Refuse(error) = resolve(true, &text, own("openai/gpt-5.4"), &models) else {
      panic!("expected refusal");
    };
    assert!(
      error.contains("could not be resolved to an available, image-capable"),
      "{error}"
    );
  }

  #[test]
  fn refuses_text_only_image_model() {
    let (models, text, _vision) = models();
    let ImageRoute::Refuse(error) = resolve(true, &text, own("faux/text-only"), &models) else {
      panic!("expected refusal");
    };
    assert!(
      error.contains("could not be resolved to an available, image-capable"),
      "{error}"
    );
  }

  #[test]
  fn the_all_roles_model_serves_as_the_image_model() {
    let (models, text, vision) = models();
    let all = |selector| image_role(RoleSource::All, Some(selector));
    assert_eq!(
            [
                resolve(true, &text, all("faux/vision"), &models),
                resolve(false, &text, all("faux/text-only"), &models),
                resolve(true, &text, all("faux/text-only"), &models),
            ],
            [
                ImageRoute::Route(vision),
                ImageRoute::None,
                ImageRoute::Refuse(
                    "modelRoles.all \"faux/text-only\" could not be resolved to an available, image-capable, authenticated model.\n\nSet imageModel to an image-capable model (\"provider/model-id\" or a bare id), change modelRoles.all, or authenticate the provider, then resend the message.".to_owned()
                ),
            ]
        );
  }
}
