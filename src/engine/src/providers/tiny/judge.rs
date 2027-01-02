#[cfg(test)]
mod tests;

use std::path::Path;
use std::sync::Arc;

use eukhe_ai::api::llama_cpp_classify::{answer_from_probabilities, render_question};
use eukhe_ai::api::ProviderClassifier;
use eukhe_ai::auth::{
  ApiKeyAuth, ApiKeyResolveInput, AuthOperationOptions, AuthResult, ProviderAuth,
};
use eukhe_ai::models::{create_provider, CreateProviderOptions, Models, Provider};
use eukhe_ai::utils::diagnostics::Thrown;
use eukhe_tiny::{
  Candidate, CatalogModel, ModelKind, Role, RoleSettings, TinyClient, TinyError, TinyHome, CATALOG,
};
use eukhe_types::pi_ai::ProviderId;
use eukhe_types::pi_ai::{
  AnyModel, ClassifierAnswer, ClassifierContext, ClassifierModel, ClassifierQuestion,
  ClassifierResult, ClassifierStopReason, IndexMap, Modality, ModelCost, ModelType,
};
use futures::future::BoxFuture;

use super::RoleUnavailable;
use crate::resources::settings::SettingsManager;

pub const LOCAL_PROVIDER: &str = "local";

pub const LOCAL_CLASSIFIER_API: &str = "eukhe-tiny";

const LOCAL_CONTEXT_WINDOW: u64 = 32_768;

struct LocalAuth;

impl ApiKeyAuth for LocalAuth {
  // The trait returns a borrowed name; this one is a literal.
  #[allow(clippy::unnecessary_literal_bound)]
  fn name(&self) -> &str {
    "Local models"
  }

  fn resolve(
    &self,
    _input: ApiKeyResolveInput,
  ) -> BoxFuture<'_, Result<Option<AuthResult>, Thrown>> {
    Box::pin(async { Ok(Some(AuthResult::default())) })
  }
}

#[must_use]
pub fn classifier_model(model: &CatalogModel) -> ClassifierModel {
  ClassifierModel {
    id: model.id.into(),
    name: model.title.into(),
    api: LOCAL_CLASSIFIER_API.to_owned(),
    provider: ProviderId::parse(LOCAL_PROVIDER),
    base_url: String::new(),
    input: vec![Modality::Text],
    input_limits: None,
    cost: ModelCost::default(),
    headers: None,
    context_window: LOCAL_CONTEXT_WINDOW,
  }
}

fn classifier_models() -> Arc<[AnyModel]> {
  CATALOG
    .iter()
    .filter(|model| matches!(model.kind, ModelKind::Text { .. }))
    .map(|model| AnyModel::Classifier(classifier_model(model)))
    .collect()
}

/// # Panics
#[must_use]
pub fn local_provider(agent_dir: &Path) -> Provider {
  let installed_home = TinyHome::under(agent_dir);
  let agent_dir = agent_dir.to_path_buf();
  let classify: eukhe_ai::api::ClassifyFn = Arc::new(move |model, context, _options| {
    let (agent_dir, model, context) = (agent_dir.clone(), model.clone(), context.clone());
    Box::pin(async move { classify(&agent_dir, &model, &context).await })
  });
  let options = CreateProviderOptions {
    id: LOCAL_PROVIDER.to_owned(),
    name: Some("Local models".to_owned()),
    auth: ProviderAuth {
      api_key: Some(Arc::new(LocalAuth)),
      oauth: None,
    },
    models: classifier_models(),
    filter_all_models: Some(Arc::new(move |models, _credential| {
      models
        .into_iter()
        .filter(|model| {
          eukhe_tiny::find(model.id())
            .is_some_and(|local| eukhe_tiny::installed(&installed_home, local))
        })
        .collect()
    })),
    classifiers: Some(IndexMap::from_iter([(
      LOCAL_CLASSIFIER_API.to_owned(),
      ProviderClassifier { classify },
    )])),
    ..CreateProviderOptions::default()
  };
  create_provider(options)
    .unwrap_or_else(|error| panic!("the local provider has a classifier: {error}"))
}

pub fn add_local_provider(models: &Models, agent_dir: &Path) {
  if models.get_provider(LOCAL_PROVIDER).is_none() {
    models.set_provider(local_provider(agent_dir));
  }
}

#[derive(Debug, Clone, thiserror::Error)]
pub enum JudgeClassifierError {
  #[error(transparent)]
  Unavailable(RoleUnavailable),
  #[error("checking the classifier models of provider {provider}: {source}")]
  Provider {
    provider: String,
    #[source]
    source: Thrown,
  },
}

/// # Errors
pub async fn judge_classifier(
  models: &Models,
  settings: &RoleSettings,
  session_model: &str,
  installed: impl Fn(&CatalogModel) -> bool,
) -> Result<ClassifierModel, JudgeClassifierError> {
  let chain = eukhe_tiny::chain(Role::Judge, settings, session_model);
  for candidate in &chain {
    let found = match candidate {
      Candidate::Local(id) => match candidate.local_model() {
        Some(local) if installed(local) => {
          models.get_model_of_type(ModelType::Classifier, LOCAL_PROVIDER, id)
        }
        Some(_) | None => None,
      },
      Candidate::Remote(selector) => {
        if let Some((provider, id)) = selector.split_once('/') {
          models
            .get_available_of_type(
              ModelType::Classifier,
              Some(provider),
              AuthOperationOptions::default(),
            )
            .await
            .map_err(|source| JudgeClassifierError::Provider {
              provider: provider.to_owned(),
              source,
            })?
            .into_iter()
            .find(|model| model.id() == id)
        } else {
          None
        }
      }
    };
    if let Some(AnyModel::Classifier(model)) = found {
      return Ok(model);
    }
  }
  Err(JudgeClassifierError::Unavailable(RoleUnavailable {
    role: Role::Judge,
    chain,
  }))
}

fn now_ms() -> u64 {
  std::time::SystemTime::now()
    .duration_since(std::time::UNIX_EPOCH)
    .map_or(0, |elapsed| {
      u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX)
    })
}

#[must_use]
pub fn answer_from_reply(
  question: &ClassifierQuestion,
  labels: &[String],
  keys: &[String],
  reply: &eukhe_tiny::ChatReply,
) -> Option<ClassifierAnswer> {
  if reply.stop == eukhe_tiny::StopReason::Length {
    return None;
  }
  let index = eukhe_tiny::parse_label(&reply.text, labels)?;
  let probabilities: Vec<f64> = (0..keys.len())
    .map(|at| if at == index { 1.0 } else { 0.0 })
    .collect();
  Some(answer_from_probabilities(question, keys, &probabilities))
}

#[derive(Debug, thiserror::Error)]
pub enum JudgeError {
  #[error(transparent)]
  Render(Thrown),
  #[error(transparent)]
  Worker(#[from] TinyError),
  #[error("local/{model} answered {reply:?}, not one of the labels {}", .labels.join(", "))]
  NotALabel {
    model: &'static str,
    reply: String,
    labels: Vec<String>,
  },
  #[error("the eukhe executable is unknown: {0}")]
  UnknownExecutable(#[source] std::io::Error),
  #[error("`local/{model}` is not a catalog model")]
  NotInCatalog { model: String },
}

/// # Errors
#[tracing::instrument(skip_all, fields(model = model.id))]
pub async fn judge_all(
  client: &TinyClient,
  model: &'static CatalogModel,
  context: &ClassifierContext,
) -> Result<IndexMap<String, ClassifierAnswer>, JudgeError> {
  let mut answers = IndexMap::new();
  for (id, question) in &context.questions {
    let labeled = render_question(context, id).map_err(JudgeError::Render)?;
    let request = eukhe_tiny::judge_request(&labeled.content, &labeled.labels);
    let reply = client.chat(model, request).await?;
    let Some(answer) = answer_from_reply(question, &labeled.labels, &labeled.keys, &reply) else {
      return Err(JudgeError::NotALabel {
        model: model.id,
        reply: reply.text.trim().to_owned(),
        labels: labeled.labels,
      });
    };
    answers.insert(id.clone(), answer);
  }
  Ok(answers)
}

#[tracing::instrument(skip_all, fields(model = %model.id))]
async fn classify(
  agent_dir: &Path,
  model: &ClassifierModel,
  context: &ClassifierContext,
) -> ClassifierResult {
  let answered = if let Some(local) = eukhe_tiny::find(&model.id) {
    match super::worker_exe() {
      Ok(worker_exe) => {
        let settings = SettingsManager::create(agent_dir, agent_dir);
        let client = super::client(agent_dir, settings.cvars(), worker_exe);
        judge_all(&client, local, context).await
      }
      Err(error) => Err(JudgeError::UnknownExecutable(error)),
    }
  } else {
    Err(JudgeError::NotInCatalog {
      model: model.id.to_string(),
    })
  };
  // The result's error message is where the failure becomes text.
  let (answers, stop_reason, error_message) = answered.map_or_else(
    |error| {
      (
        IndexMap::new(),
        ClassifierStopReason::Error,
        Some(error.to_string()),
      )
    },
    |answers| (answers, ClassifierStopReason::Stop, None),
  );
  ClassifierResult {
    api: model.api.clone(),
    provider: model.provider.clone(),
    model: model.id.clone(),
    answers,
    usage: None,
    stop_reason,
    error_message,
    timestamp: now_ms(),
  }
}
