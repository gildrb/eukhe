use serde_json::json;

use super::*;
use crate::utils::diagnostics::ErrorObject;

fn any_model(value: serde_json::Value) -> AnyModel {
  serde_json::from_value(value).unwrap()
}

fn base(extra: serde_json::Value) -> serde_json::Value {
  let mut value = json!({
      "id": "m", "name": "M", "api": "x", "provider": "p", "baseUrl": "https://x",
      "input": ["text"], "cost": { "input": 0, "output": 0, "cacheRead": 0, "cacheWrite": 0 }
  });
  if let (Some(target), serde_json::Value::Object(extra)) = (value.as_object_mut(), extra) {
    target.extend(extra);
  }
  value
}

#[test]
fn narrows_model_types_including_legacy_chat_models() {
  let chat = any_model(base(
    json!({ "reasoning": false, "contextWindow": 1, "maxTokens": 1 }),
  ));
  let image = any_model(base(json!({ "type": "image", "output": ["image"] })));
  let classifier = any_model(base(json!({ "type": "classifier", "contextWindow": 10 })));
  assert_eq!(get_model_type(&chat), ModelType::Chat);
  assert!(is_model_type(&image, ModelType::Image));
  assert!(assert_chat_model(&chat).is_ok());
  assert!(assert_image_model(&image).is_ok());
  assert!(assert_classifier_model(&classifier).is_ok());
  let error = assert_chat_model(&image).unwrap_err();
  assert_eq!(error.code, ModelsErrorCode::Provider);
  assert_eq!(error.message, "Model p/m is not a chat model");
  assert_eq!(
    assert_image_model(&chat).unwrap_err().message,
    "Model p/m is not an image model"
  );
  assert_eq!(
    assert_classifier_model(&chat).unwrap_err().message,
    "Model p/m is not a classifier model"
  );
}

#[test]
fn builds_error_results() {
  let AnyModel::Image(image) = any_model(base(json!({ "type": "image", "output": ["image"] })))
  else {
    panic!("image model")
  };
  let result = image_error_result(
    &image,
    &ErrorObject::new("boom").thrown(),
    /*aborted*/ true,
  );
  assert_eq!(result.stop_reason, ImagesStopReason::Aborted);
  assert_eq!(result.error_message.as_deref(), Some("boom"));
  assert_eq!(result.output.len(), 0);
  let AnyModel::Classifier(classifier) =
    any_model(base(json!({ "type": "classifier", "contextWindow": 10 })))
  else {
    panic!("classifier model")
  };
  let result = classifier_error_result(
    &classifier,
    &ErrorObject::new("bad").thrown(),
    /*aborted*/ false,
  );
  assert_eq!(result.stop_reason, ClassifierStopReason::Error);
  assert!(result.answers.is_empty());
  assert_eq!((result.api.as_str(), result.model.as_ref()), ("x", "m"));
}
