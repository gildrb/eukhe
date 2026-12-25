use std::sync::Arc;

use eukhe_types::pi_ai::{
  AnyModel, AssistantImages, ClassifierContext, ClassifierModel, ClassifierResult,
  ClassifierStopReason, ImageModel, ImagesStopReason, IndexMap, Modality, Model, ModelType,
};

use super::diagnostics::Thrown;
use super::models_error::{ModelsError, ModelsErrorCode};
use super::now_ms;

/// The type of a model. Models without `type` are chat models.
#[must_use]
pub const fn get_model_type(model: &AnyModel) -> ModelType {
  model.model_type()
}

/// Runtime-checked model type test, including legacy chat models without `type`.
#[must_use]
pub fn is_model_type(model: &AnyModel, model_type: ModelType) -> bool {
  get_model_type(model) == model_type
}

/// Narrow to a chat model.
///
/// # Errors
///
/// `provider` [`ModelsError`] when the model is not a chat model.
pub fn assert_chat_model(model: &AnyModel) -> Result<&Model, ModelsError> {
  let AnyModel::Chat(chat) = model else {
    return Err(not_a(model, "a chat"));
  };
  Ok(chat)
}

/// Narrow to an image model.
///
/// # Errors
///
/// `provider` [`ModelsError`] when the model is not an image model.
pub fn assert_image_model(model: &AnyModel) -> Result<&ImageModel, ModelsError> {
  let AnyModel::Image(image) = model else {
    return Err(not_a(model, "an image"));
  };
  Ok(image)
}

/// Narrow to a classifier model.
///
/// # Errors
///
/// `provider` [`ModelsError`] when the model is not a classifier model.
pub fn assert_classifier_model(model: &AnyModel) -> Result<&ClassifierModel, ModelsError> {
  let AnyModel::Classifier(classifier) = model else {
    return Err(not_a(model, "a classifier"));
  };
  Ok(classifier)
}

/// Rejects classifier images for models whose catalog entry does not accept image input.
///
/// # Errors
///
/// `provider` [`ModelsError`] when `context` has images and the model's
/// `input` lacks `image`.
pub fn assert_classifier_input_supported(
  model: &ClassifierModel,
  context: &ClassifierContext,
) -> Result<(), ModelsError> {
  if context
    .images
    .as_ref()
    .is_some_and(|images| !images.is_empty())
    && !model.input.contains(&Modality::Image)
  {
    return Err(ModelsError::new(
      ModelsErrorCode::Provider,
      format!(
        "Model {}/{} does not accept image input",
        model.provider, model.id
      ),
    ));
  }
  Ok(())
}

/// `Model <provider>/<id> is not <kind> model`.
fn not_a(model: &AnyModel, kind: &str) -> ModelsError {
  ModelsError::new(
    ModelsErrorCode::Provider,
    format!(
      "Model {}/{} is not {kind} model",
      model.provider(),
      model.id()
    ),
  )
}

/// The failed result of an image-generation request.
#[must_use]
pub fn image_error_result(model: &ImageModel, error: &Thrown, aborted: bool) -> AssistantImages {
  AssistantImages {
    api: model.api.clone(),
    provider: model.provider.clone(),
    model: Arc::clone(&model.id),
    output: Vec::new(),
    response_id: None,
    usage: None,
    stop_reason: if aborted {
      ImagesStopReason::Aborted
    } else {
      ImagesStopReason::Error
    },
    error_message: Some(error.to_string()),
    timestamp: now_ms(),
  }
}

/// The failed result of a classifier request.
#[must_use]
pub fn classifier_error_result(
  model: &ClassifierModel,
  error: &Thrown,
  aborted: bool,
) -> ClassifierResult {
  ClassifierResult {
    api: model.api.clone(),
    provider: model.provider.clone(),
    model: Arc::clone(&model.id),
    answers: IndexMap::new(),
    usage: None,
    stop_reason: if aborted {
      ClassifierStopReason::Aborted
    } else {
      ClassifierStopReason::Error
    },
    error_message: Some(error.to_string()),
    timestamp: now_ms(),
  }
}

#[cfg(test)]
#[path = "model_operations_tests.rs"]
mod tests;
