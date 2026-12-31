use std::borrow::Cow;

use eukhe_types::pi_ai::IndexMap;
use serde::de::DeserializeOwned;
use serde::Deserialize;
use serde_json::value::RawValue;

use eukhe_types::pi_ai::{ClassifierModel, ImageModel, Model, ModelType};

macro_rules! provider_model_catalogs {
  ($chat:ident, $image:ident, $classifier:ident, $provider:literal) => {
    static MODEL_GROUPS: std::sync::LazyLock<$crate::model_catalog::ModelGroups> =
      std::sync::LazyLock::new(|| {
        $crate::model_catalog::parse_model_groups(include_str!(concat!(
          env!("CARGO_MANIFEST_DIR"),
          "/src/providers/data/",
          $provider,
          ".json"
        )))
      });

    pub static $chat: std::sync::LazyLock<$crate::model_catalog::ChatModelCatalog> =
      std::sync::LazyLock::new(|| {
        $crate::model_catalog::flatten_chat_model_catalog($provider, &MODEL_GROUPS)
      });

    pub static $image: std::sync::LazyLock<$crate::model_catalog::ImageModelCatalog> =
      std::sync::LazyLock::new(|| {
        $crate::model_catalog::flatten_image_model_catalog($provider, &MODEL_GROUPS)
      });

    pub static $classifier: std::sync::LazyLock<$crate::model_catalog::ClassifierModelCatalog> =
      std::sync::LazyLock::new(|| {
        $crate::model_catalog::flatten_classifier_model_catalog($provider, &MODEL_GROUPS)
      });
  };
}

pub(crate) use provider_model_catalogs;

pub type ModelGroups = IndexMap<String, IndexMap<String, &'static RawValue>>;

pub type ChatModelCatalog = IndexMap<String, Model>;

pub type ImageModelCatalog = IndexMap<String, ImageModel>;

pub type ClassifierModelCatalog = IndexMap<String, ClassifierModel>;

/// # Panics
#[must_use]
pub fn parse_model_groups(json: &'static str) -> ModelGroups {
  serde_json::from_str(json).expect("generated provider data is a JSON object of model groups")
}

#[derive(Deserialize)]
struct ModelHead<'a> {
  #[serde(rename = "type")]
  model_type: ModelType,
  #[serde(borrow)]
  id: Cow<'a, str>,
}

fn flatten_model_catalog<T>(
  groups: &ModelGroups,
  model_type: ModelType,
  decode: impl Fn(&str, ModelType) -> Option<(String, T)>,
) -> IndexMap<String, T> {
  let capacity = groups
    .values()
    .flat_map(IndexMap::keys)
    .filter(|key| {
      key
        .split_once(':')
        .is_some_and(|(kind, _)| kind == model_type.as_str())
    })
    .count();
  let mut catalog = IndexMap::with_capacity(capacity);
  catalog.extend(
    groups
      .values()
      .flat_map(IndexMap::values)
      .filter_map(|row| decode(row.get(), model_type)),
  );
  catalog
}

fn tagged_model<T: DeserializeOwned>(json: &str, kind: ModelType) -> Option<(String, T)> {
  let head: ModelHead = serde_json::from_str(json).ok()?;
  (head.model_type == kind).then(|| {
    let parsed = serde_json::from_str(json)
      .unwrap_or_else(|error| panic!("generated catalog model {} is invalid: {error}", head.id));
    (head.id.into_owned(), parsed)
  })
}

/// # Panics
#[must_use]
pub fn flatten_chat_model_catalog(_provider: &str, groups: &ModelGroups) -> ChatModelCatalog {
  flatten_model_catalog(groups, ModelType::Chat, |json, kind| {
    if let Ok(model) = serde_json::from_str::<Model>(json) {
      return (model.model_type.is_some() && json.starts_with('{'))
        .then(|| (model.id.to_string(), model));
    }
    tagged_model(json, kind)
  })
}

/// # Panics
#[must_use]
pub fn flatten_image_model_catalog(_provider: &str, groups: &ModelGroups) -> ImageModelCatalog {
  flatten_model_catalog(groups, ModelType::Image, tagged_model)
}

/// # Panics
#[must_use]
pub fn flatten_classifier_model_catalog(
  _provider: &str,
  groups: &ModelGroups,
) -> ClassifierModelCatalog {
  flatten_model_catalog(groups, ModelType::Classifier, tagged_model)
}
