use eukhe_ai::providers::faux::{faux_provider, RegisterFauxProviderOptions};
use serde_json::json;

use super::*;
use eukhe_ai::models::{create_models, CreateModelsOptions};
use eukhe_chord::context::BACKGROUND_CONTEXT;

fn context() -> &'static Context {
  &BACKGROUND_CONTEXT
}

fn faux_models() -> Models {
  let models = create_models(CreateModelsOptions::default());
  models.set_provider(faux_provider(RegisterFauxProviderOptions::default()).provider);
  models
}

fn args(value: serde_json::Value) -> JsonValue {
  JsonValue::from(value)
}

fn ids(value: &JsonValue) -> Vec<String> {
  let value = serde_json::Value::from(value);
  value
    .as_array()
    .expect("a model list")
    .iter()
    .map(|model| model["id"].as_str().expect("an id").to_owned())
    .collect()
}

#[test]
fn maps_globals_to_tools() {
  assert_eq!(
    MODEL_CALL_GLOBALS.map(model_call_tool),
    [Some(CLASSIFY_TOOL), Some(GENERATE_IMAGES_TOOL)]
  );
  assert_eq!(model_call_tool("models.getModelOfType"), None);
}

#[test]
fn describes_values() {
  let values = [
    None,
    Some(json!(null)),
    Some(json!([])),
    Some(json!([1])),
    Some(json!({})),
    Some(json!({ "prompt": "x" })),
    Some(json!({ "a": 1, "b": 2, "c": 3, "d": 4, "e": 5, "f": 6, "g": 7 })),
    Some(json!("s")),
    Some(json!(1)),
    Some(json!(true)),
  ];
  let described: Vec<String> = values
    .iter()
    .map(|value| describe_value(value.as_ref()))
    .collect();
  assert_eq!(
    described,
    [
      "undefined",
      "null",
      "an empty array",
      "an array",
      "{}",
      "{ prompt }",
      "{ a, b, c, d, e, f, ... }",
      "a string",
      "a number",
      "a boolean",
    ]
  );
}

/// The script's message of a failed call.
fn rendered<T>(result: Result<T, ModelsCallError>) -> Result<T, String> {
  result.map_err(|error| error.to_string())
}

#[test]
fn rejects_unknown_model_types() {
  assert_eq!(
    rendered(to_model_type(Some(&json!("image")))),
    Ok(ModelType::Image)
  );
  assert_eq!(
    rendered(to_model_type(Some(&json!("text")))),
    Err("Unknown model type \"text\". Use \"chat\", \"image\", or \"classifier\".".to_owned())
  );
  assert_eq!(
    rendered(to_model_type(None)),
    Err("Unknown model type undefined. Use \"chat\", \"image\", or \"classifier\".".to_owned())
  );
  assert_eq!(
    rendered(to_provider(Some(&json!(3)))),
    Err("provider must be a string".to_owned())
  );
}

#[test]
fn checks_classifier_contexts() {
  let fail = |problem: &str| {
    Err(format!(
      "models.classify() {problem}. Expected context: {CLASSIFIER_CONTEXT_SHAPE}."
    ))
  };
  let cases = [
            (None, "expects a context object as its second argument, got undefined"),
            (Some(json!({ "questions": {} })), "context.state must be an object, got undefined"),
            (
                Some(json!({ "state": {}, "images": {} })),
                "context.images must be an array, got {}",
            ),
            (
                Some(json!({ "state": {}, "images": [{ "type": "image", "data": "x" }] })),
                "context.images[0] must be an image block, got { type, data }",
            ),
            (
                Some(json!({ "state": {}, "questions": {} })),
                "context.questions must map question IDs to questions, got {}",
            ),
            (
                Some(json!({ "state": {}, "questions": { "q": "x" } })),
                "context.questions.q must be a question object, got a string",
            ),
            (
                Some(json!({ "state": {}, "questions": { "q": { "type": "bool" } } })),
                "context.questions.q.instructions must be a string",
            ),
            (
                Some(json!({ "state": {}, "questions": { "q": { "type": "choice", "instructions": "i", "criteria": {} } } })),
                "context.questions.q is a \"choice\" question, so criteria must map each label to its meaning",
            ),
            (
                Some(json!({ "state": {}, "questions": { "q": { "type": "score", "instructions": "i", "criteria": [1] } } })),
                "context.questions.q is a \"score\" question, so criteria must list the levels as strings, lowest first",
            ),
            (
                Some(json!({ "state": {}, "questions": { "q": { "type": "bool", "instructions": "i", "criteria": { "true": "y" } } } })),
                "context.questions.q is a \"bool\" question, so criteria must be { true: string, false: string }",
            ),
            (
                Some(json!({ "state": {}, "questions": { "q": { "type": "rank", "instructions": "i" } } })),
                "context.questions.q.type must be \"choice\", \"score\", or \"bool\", got \"rank\"",
            ),
        ];
  for (value, problem) in cases {
    assert_eq!(
      rendered(check_classifier_context(value.as_ref())),
      fail(problem),
      "{problem}"
    );
  }
  let valid = json!({
      "state": { "x": 1 },
      "questions": {
          "c": { "type": "choice", "instructions": "i", "criteria": { "a": "A" } },
          "s": { "type": "score", "instructions": "i", "criteria": ["low", "high"] },
          "b": { "type": "bool", "instructions": "i", "criteria": { "true": "y", "false": "n" } }
      }
  });
  assert_eq!(rendered(check_classifier_context(Some(&valid))), Ok(()));
  let read: SessionResult<ClassifierContext> = read_context("models.classify", Some(&valid));
  assert!(read.is_ok(), "{read:?}");
}

#[test]
fn checks_images_contexts() {
  let fail = |problem: &str| {
    Err(format!("models.generateImages() {problem}. Expected context: {{ input: [{{ type: \"text\", text: <prompt> }}, ...optional {{ type: \"image\", data: <base64>, mimeType }} references] }}."))
  };
  assert_eq!(
    rendered(check_images_context(Some(&json!("draw")))),
    fail("expects a context object as its second argument, got a string")
  );
  assert_eq!(
    rendered(check_images_context(Some(&json!({ "prompt": "draw" })))),
    fail("context.input must be a non-empty array of blocks, got undefined")
  );
  assert_eq!(
    rendered(check_images_context(Some(&json!({ "input": [] })))),
    fail("context.input must be a non-empty array of blocks, got an empty array")
  );
  assert_eq!(
    rendered(check_images_context(Some(
      &json!({ "input": [{ "type": "text", "text": "t" }, { "text": "t" }] })
    ))),
    fail("context.input[1] must be a text or image block, got { text }")
  );
  assert_eq!(
    rendered(check_images_context(Some(
      &json!({ "input": [{ "type": "text", "text": "t" }, { "type": "image", "data": "d", "mimeType": "image/png" }] })
    ))),
    Ok(())
  );
}

#[test]
fn resolves_models_by_provider_and_id() {
  let models = faux_models();
  let hint =
    "List the classifier models you can use with models.getAvailableOfType(\"classifier\").";
  assert_eq!(
    rendered(
      resolve_model(
        "models.classify",
        ModelType::Classifier,
        Some(&json!({ "provider": "faux", "id": "faux-1" })),
        &models
      )
      .map(|model| model.id().to_owned())
    ),
    Err(format!(
      "\"faux/faux-1\" is a chat model, not a classifier model. {hint}"
    ))
  );
  assert_eq!(
    rendered(
      resolve_model(
        "models.classify",
        ModelType::Classifier,
        Some(&json!({ "provider": "faux", "id": "nope" })),
        &models
      )
      .map(|model| model.id().to_owned())
    ),
    Err(format!("Unknown classifier model \"faux/nope\". {hint}"))
  );
  assert_eq!(
            rendered(resolve_model("models.classify", ModelType::Classifier, None, &models).map(|model| model.id().to_owned())),
            Err(format!("models.classify() expects a classifier model as its first argument, got undefined. models.getModelOfType() returns undefined for an unknown provider or id. {hint}"))
        );
  assert_eq!(
            rendered(resolve_model("models.generateImages", ModelType::Image, Some(&json!("faux-1")), &models).map(|model| model.id().to_owned())),
            Err("models.generateImages() expects an image model as its first argument, got a string. List the image models you can use with models.getAvailableOfType(\"image\").".to_owned())
        );
}

#[tokio::test]
async fn lists_models_of_a_type_by_provider() {
  let models = faux_models();
  let listed = catalog_call(
    "models.getModelsOfType",
    Some(&args(json!(["chat", "faux"]))),
    &models,
    context(),
  )
  .await
  .expect("a list")
  .expect("defined");
  assert_eq!(ids(&listed), ["faux-1"]);
  let other = catalog_call(
    "models.getModelsOfType",
    Some(&args(json!(["chat", "other"]))),
    &models,
    context(),
  )
  .await
  .expect("a list")
  .expect("defined");
  assert_eq!(ids(&other), Vec::<String>::new());
  let images = catalog_call(
    "models.getModelsOfType",
    Some(&args(json!(["image", "faux"]))),
    &models,
    context(),
  )
  .await
  .expect("a list")
  .expect("defined");
  assert_eq!(ids(&images), Vec::<String>::new());
}

#[tokio::test]
async fn gets_one_model_by_three_strings() {
  let models = faux_models();
  let found = catalog_call(
    "models.getModelOfType",
    Some(&args(json!(["chat", "faux", "faux-1"]))),
    &models,
    context(),
  )
  .await
  .expect("a model")
  .expect("defined");
  let found = serde_json::Value::from(&found);
  assert_eq!(
    (found["id"].clone(), found.get("headers")),
    (json!("faux-1"), None)
  );
  assert_eq!(
    rendered(
      catalog_call(
        "models.getModelOfType",
        Some(&args(json!(["classifier", "faux", "faux-1"]))),
        &models,
        context()
      )
      .await
    ),
    Ok(None)
  );
  assert_eq!(
            rendered(catalog_call("models.getModelOfType", Some(&args(json!(["classifier", "faux/faux-1"]))), &models, context()).await),
            Err("models.getModelOfType(type, provider, id) expects three strings, got (a string, a string). The provider and the id are separate arguments, for example models.getModelOfType(\"classifier\", \"typesafe\", \"jev-latest\").".to_owned())
        );
  assert_eq!(
    rendered(catalog_call("models.getModelsOfType", None, &models, context()).await),
    Err("Unknown model type undefined. Use \"chat\", \"image\", or \"classifier\".".to_owned())
  );
}
