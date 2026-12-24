use eukhe_ai::models::registry_clamp_thinking_level;
use eukhe_ai::quirks::supports_service_tier;
use eukhe_types::ai::ServiceTier;

use super::resolver::{find_exact_model_reference_match, model_reference};
use eukhe_types::ai::{Model, ModelInput, ModelThinkingLevel};

#[derive(Debug, Clone, PartialEq)]
pub struct ResolvedImageModel {
  pub model: Model,
  pub thinking_level: ModelThinkingLevel,
  pub service_tier: Option<ServiceTier>,
}

fn takes_image_input(model: &Model) -> bool {
  model.input.contains(&ModelInput::Image)
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ImageModelRoutingError {
  #[error(
        "This turn attaches images, but the selected model ({session_model}) does not accept image input.\n\nPick one:\n- Switch the session model to an image-capable one with /model, or\n- Set imageModel in settings.json to an image-capable model (\"provider/model-id\" or a bare id), e.g. \"anthropic/claude-sonnet-4-5\"\n\nThen resend the message. Without it the request would silently drop the images."
    )]
  ImageModelRequired { session_model: String },
  #[error(
        "imageModel \"{reference}\" could not be resolved to an available, image-capable, authenticated model.\n\nFix the imageModel setting (settings.json) or authenticate the provider, then resend the message."
    )]
  ImageModelUnusable { reference: String },
}

pub struct ImageModelRoutingInputs<'a> {
  pub session_model: &'a Model,
  pub thinking_level: ModelThinkingLevel,
  pub service_tier: Option<ServiceTier>,
  pub image_model_reference: Option<&'a str>,
  pub available_models: &'a [Model],
  pub has_configured_auth: &'a dyn Fn(&Model) -> bool,
  pub block_images: bool,
}

/// # Errors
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
  let image_model = find_exact_model_reference_match(reference, inputs.available_models)
    .filter(|model| takes_image_input(model) && (inputs.has_configured_auth)(model))
    .ok_or_else(|| ImageModelRoutingError::ImageModelUnusable {
      reference: reference.to_owned(),
    })?;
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
mod tests {
  use super::*;
  use eukhe_types::pi_ai::Api;

  fn model(id: &str, image: bool) -> Model {
    Model {
      id: id.into(),
      name: id.into(),
      api: Api::parse("anthropic-messages"),
      provider: "anthropic".to_string(),
      base_url: "https://x".to_string(),
      reasoning: true,
      thinking_level_map: None,
      input: if image {
        vec![ModelInput::Text, ModelInput::Image]
      } else {
        vec![ModelInput::Text]
      },
      cost: eukhe_types::ai::ModelCost {
        input: 1.0.into(),
        output: 2.0.into(),
        cache_read: 0.0.into(),
        cache_write: 0.0.into(),
      },
      context_window: 200_000,
      max_tokens: 8192,
      max_tokens_explicit: false,
      featured: None,
      headers: None,
      compat: None,
      int: None,
      tps: None,
    }
  }

  fn inputs<'a>(
    session_model: &'a Model,
    reference: Option<&'a str>,
    available: &'a [Model],
    block_images: bool,
  ) -> ImageModelRoutingInputs<'a> {
    ImageModelRoutingInputs {
      session_model,
      thinking_level: ModelThinkingLevel::High,
      service_tier: Some(ServiceTier::Priority),
      image_model_reference: reference,
      available_models: available,
      has_configured_auth: &|_| true,
      block_images,
    }
  }

  #[test]
  fn routes_image_turns_to_image_model() {
    let session = model("claude-opus-4-7-text-only", false);
    let image_model = model("claude-haiku-4-5", true);
    let available = vec![session.clone(), image_model];
    let inputs = inputs(&session, Some("claude-haiku-4-5"), &available, false);
    let resolved = resolve_image_model_override(&inputs).unwrap().unwrap();
    assert_eq!(resolved.model.id.as_ref(), "claude-haiku-4-5");
    assert_eq!(resolved.thinking_level, ModelThinkingLevel::High);
    assert_eq!(resolved.service_tier, Some(ServiceTier::Default));
  }

  #[test]
  fn vision_session_model_serves_image_turns() {
    let session = model("claude-opus-4-7", true);
    let available = vec![session.clone()];
    let inputs = inputs(&session, Some("claude-opus-4-7"), &available, false);
    assert_eq!(resolve_image_model_override(&inputs).unwrap(), None);
  }

  #[test]
  fn blocked_images_stay_on_the_session_model() {
    let session = model("claude-opus-4-7-text-only", false);
    let available = vec![session.clone()];
    let inputs = inputs(&session, Some("claude-haiku-4-5"), &available, true);
    assert_eq!(resolve_image_model_override(&inputs).unwrap(), None);
  }

  #[test]
  fn refuses_without_image_model() {
    let session = model("claude-opus-4-7-text-only", false);
    let available = vec![session.clone()];
    let inputs = inputs(&session, None, &available, false);
    let error = resolve_image_model_override(&inputs)
      .unwrap_err()
      .to_string();
    assert!(error.contains("does not accept image input"), "{error}");
    assert!(error.contains("Set imageModel in settings.json"), "{error}");
  }

  #[test]
  fn refuses_unusable_reference() {
    let session = model("claude-opus-4-7-text-only", false);
    let available = vec![session.clone()];
    let inputs = inputs(&session, Some("openai/gpt-5.4"), &available, false);
    let error = resolve_image_model_override(&inputs)
      .unwrap_err()
      .to_string();
    assert!(error.contains("could not be resolved"), "{error}");
  }

  #[test]
  fn refuses_text_only_image_model() {
    let session = model("claude-opus-4-7-text-only", false);
    let backup = model("deepseek-v4-pro", false);
    let available = vec![session.clone(), backup];
    let inputs = inputs(
      &session,
      Some("deepseek/deepseek-v4-pro"),
      &available,
      false,
    );
    let error = resolve_image_model_override(&inputs)
      .unwrap_err()
      .to_string();
    assert!(error.contains("could not be resolved"), "{error}");
  }

  #[test]
  fn refuses_unauthenticated_image_model() {
    let session = model("claude-opus-4-7-text-only", false);
    let image_model = model("claude-haiku-4-5", true);
    let available = vec![session.clone(), image_model];
    let mut inputs = inputs(&session, Some("claude-haiku-4-5"), &available, false);
    inputs.has_configured_auth = &|model| model.id.as_ref() != "claude-haiku-4-5";
    let error = resolve_image_model_override(&inputs)
      .unwrap_err()
      .to_string();
    assert!(error.contains("could not be resolved"), "{error}");
  }

  #[test]
  fn priority_tier_kept_on_fast_mode_models() {
    let session = model("claude-opus-4-7-text-only", false);
    let mut image_model = model("gpt-5.4", true);
    image_model.provider = "openai".to_string();
    image_model.api = Api::parse("openai-responses");
    let available = vec![session.clone(), image_model];
    let inputs = inputs(&session, Some("openai/gpt-5.4"), &available, false);
    let resolved = resolve_image_model_override(&inputs).unwrap().unwrap();
    assert_eq!(resolved.service_tier, Some(ServiceTier::Priority));
  }
}
