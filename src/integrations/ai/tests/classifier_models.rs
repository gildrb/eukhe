mod common;

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use common::{ambient_auth, api_key, assert_json_eq, now, now_f64, oauth, silent_streams, store};
use eukhe_ai::api::ProviderClassifier;
use eukhe_ai::auth::{AuthOperationOptions, InMemoryCredentialStore, ProviderAuth};
use eukhe_ai::models::{
  create_models, create_provider, get_model_type, CreateModelsOptions, CreateProviderOptions,
  ModelsClassifierOptions, ProviderApi,
};
use eukhe_ai::providers::all::builtin_models;
use eukhe_ai::utils::model_operations::assert_classifier_model;
use eukhe_types::pi_ai::{
  AnyModel, ClassifierContext, ClassifierModel, ClassifierResult, ClassifierStopReason, IndexMap,
  Model, ModelType,
};
use serde_json::json;

fn classifier_model(provider: &str, id: &str) -> ClassifierModel {
  serde_json::from_value(json!({
      "type": "classifier",
      "id": id,
      "name": id,
      "api": "test-classifier",
      "provider": provider,
      "baseUrl": "https://example.test/v1",
      "input": ["text"],
      "cost": { "input": 0, "output": 0, "cacheRead": 0, "cacheWrite": 0 },
      "contextWindow": 1000,
  }))
  .expect("classifier model")
}

fn chat_model(provider: &str, id: &str) -> Model {
  serde_json::from_value(json!({
      "id": id,
      "name": id,
      "api": "test-chat",
      "provider": provider,
      "baseUrl": "https://example.test/v1",
      "reasoning": false,
      "input": ["text"],
      "cost": { "input": 0, "output": 0, "cacheRead": 0, "cacheWrite": 0 },
      "contextWindow": 1000,
      "maxTokens": 100,
  }))
  .expect("chat model")
}

fn context() -> ClassifierContext {
  serde_json::from_value(json!({
      "state": { "text": "yes" },
      "questions": {
          "approved": {
              "type": "bool",
              "instructions": "Does this express approval?",
              "criteria": { "true": "Approval", "false": "No approval" },
          },
      },
  }))
  .expect("classifier context")
}

fn ambient() -> ProviderAuth {
  ProviderAuth {
    api_key: Some(ambient_auth()),
    oauth: None,
  }
}

#[tokio::test]
async fn keeps_chat_and_classifier_entries_with_the_same_provider_and_id_separate() {
  let chat = chat_model("test", "shared");
  let classifier = classifier_model("test", "shared");
  let classify: eukhe_ai::api::ClassifyFn = Arc::new(|model: &ClassifierModel, _, _| {
    let result: ClassifierResult = serde_json::from_value(json!({
        "api": model.api,
        "provider": model.provider,
        "model": model.id,
        "answers": { "approved": { "type": "bool", "probability": 0.9 } },
        "stopReason": "stop",
        "timestamp": now(),
    }))
    .expect("classifier result");
    Box::pin(async move { result })
  });
  let provider = create_provider(CreateProviderOptions {
    id: "test".into(),
    auth: ambient(),
    models: vec![
      AnyModel::Chat(chat.clone()),
      AnyModel::Classifier(classifier.clone()),
    ]
    .into(),
    api: Some(ProviderApi::ByApi(IndexMap::from([(
      "test-chat".to_owned(),
      silent_streams(),
    )]))),
    classifiers: Some(IndexMap::from([(
      "test-classifier".to_owned(),
      ProviderClassifier { classify },
    )])),
    ..CreateProviderOptions::default()
  })
  .expect("provider");
  let models = create_models(CreateModelsOptions::default());
  models.set_provider(provider);

  let listed_chat = models.get_model("test", "shared").expect("chat");
  assert_eq!(
    get_model_type(&AnyModel::Chat(listed_chat)),
    ModelType::Chat
  );
  assert_eq!(
    models
      .get_model_of_type(ModelType::Classifier, "test", "shared")
      .map(|model| model.model_type()),
    Some(ModelType::Classifier)
  );
  assert_eq!(
    models.get_models_of_type(ModelType::Classifier, None),
    [AnyModel::Classifier(classifier.clone())]
  );
  assert_eq!(models.get_all_models(None).len(), 2);
  assert_eq!(
    models
      .get_available_of_type(ModelType::Classifier, None, AuthOperationOptions::default())
      .await
      .expect("available"),
    [AnyModel::Classifier(classifier.clone())]
  );
  let result = models
    .classify(&classifier, &context(), ModelsClassifierOptions::default())
    .await;
  assert_json_eq(
    &result.answers.get("approved"),
    &json!({ "type": "bool", "probability": 0.9 }),
  );
}

fn with_images(images: &serde_json::Value) -> ClassifierContext {
  serde_json::from_value(json!({
      "state": { "text": "yes" },
      "questions": {
          "approved": {
              "type": "bool",
              "instructions": "Does this express approval?",
              "criteria": { "true": "Approval", "false": "No approval" },
          },
      },
      "images": images,
  }))
  .expect("classifier context")
}

#[tokio::test]
async fn rejects_images_for_classifier_models_without_image_input_before_calling_the_provider() {
  let classifier = classifier_model("test", "text-only");
  let calls = Arc::new(AtomicUsize::new(0));
  let counter = Arc::clone(&calls);
  let classify: eukhe_ai::api::ClassifyFn = Arc::new(move |model: &ClassifierModel, _, _| {
    counter.fetch_add(1, Ordering::SeqCst);
    let result: ClassifierResult = serde_json::from_value(json!({
        "api": model.api,
        "provider": model.provider,
        "model": model.id,
        "answers": {},
        "stopReason": "stop",
        "timestamp": now(),
    }))
    .expect("classifier result");
    Box::pin(async move { result })
  });
  let provider = create_provider(CreateProviderOptions {
    id: "test".into(),
    auth: ambient(),
    models: vec![AnyModel::Classifier(classifier.clone())].into(),
    classifiers: Some(IndexMap::from([(
      "test-classifier".to_owned(),
      ProviderClassifier { classify },
    )])),
    ..CreateProviderOptions::default()
  })
  .expect("provider");
  let models = create_models(CreateModelsOptions::default());
  models.set_provider(provider);

  let result = models
    .classify(
      &classifier,
      &with_images(&json!([{ "type": "image", "data": "aW1hZ2U=", "mimeType": "image/png" }])),
      ModelsClassifierOptions::default(),
    )
    .await;
  let without_images = models
    .classify(
      &classifier,
      &with_images(&json!([])),
      ModelsClassifierOptions::default(),
    )
    .await;

  assert_eq!(result.stop_reason, ClassifierStopReason::Error);
  assert_eq!(
    result.error_message.as_deref(),
    Some("Model test/text-only does not accept image input")
  );
  assert_eq!(without_images.stop_reason, ClassifierStopReason::Stop);
  assert_eq!(calls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn lists_openai_decisions_models_only_for_api_key_credentials() {
  let api_key_store = Arc::new(InMemoryCredentialStore::new());
  store(api_key_store.as_ref(), "openai", api_key("secret")).await;
  let oauth_store = Arc::new(InMemoryCredentialStore::new());
  store(
    oauth_store.as_ref(),
    "openai",
    oauth("access", "refresh", now_f64() + 3_600_000.0),
  )
  .await;

  let with_api_key = builtin_models(CreateModelsOptions {
    credentials: Some(api_key_store),
    ..CreateModelsOptions::default()
  });
  let with_oauth = builtin_models(CreateModelsOptions {
    credentials: Some(oauth_store),
    ..CreateModelsOptions::default()
  });

  let api_key_ids: Vec<String> = with_api_key
    .get_available_of_type(
      ModelType::Classifier,
      Some("openai"),
      AuthOperationOptions::default(),
    )
    .await
    .expect("available")
    .iter()
    .map(|model| model.id().to_owned())
    .collect();
  assert_eq!(api_key_ids, ["gpt-6-luna"]);
  assert_eq!(
    with_oauth
      .get_available_of_type(
        ModelType::Classifier,
        Some("openai"),
        AuthOperationOptions::default(),
      )
      .await
      .expect("available"),
    []
  );
  assert!(with_oauth
    .get_available(Some("openai"), AuthOperationOptions::default())
    .await
    .expect("available")
    .iter()
    .any(|model| model.id.as_ref() == "gpt-6-luna"));
}

#[test]
fn rejects_chat_models_at_the_classifier_entry_point_at_runtime() {
  let chat = AnyModel::Chat(chat_model("test", "chat"));
  let error = assert_classifier_model(&chat).expect_err("chat model rejected");
  assert!(error.message.contains("is not a classifier model"));
}
