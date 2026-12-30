use eukhe_ai::utils::text::MessageContent;
use std::fmt;
use std::path::{Path, PathBuf};

use eukhe_ai::models::{Models, ModelsSimpleStreamOptions};
use eukhe_ai::types::{SimpleStreamOptions, StreamOptions};
use eukhe_tiny::{CatalogModel, ChatRequest, ChatRole, Device, EngineOptions, FallbackChain};
use eukhe_types::model_roles::ModelRole;
use eukhe_types::pi_ai::{
  Context as PiContext, Message, Model, StopReason, UserContent, UserMessage,
};
use serde_json::Value;

use crate::providers::models::roles::role_model;
use crate::resources::settings::cvar::{table, Cvars, Decl};

pub use eukhe_tiny::{Candidate, Pick, Role, RoleSettings, TinyClient, TinyError, TinyHome};

pub mod judge;
pub mod salience;
#[cfg(test)]
mod smoke_tests;
#[cfg(test)]
mod tests;
pub mod title;

fn role_decls(role: Role) -> (ModelRole, &'static Decl) {
  match role {
    Role::Tiny => (ModelRole::Titles, &table::FALLBACK_CHAIN_TINY),
    Role::Judge => (ModelRole::Judge, &table::FALLBACK_CHAIN_JUDGE),
    Role::Translate => (ModelRole::Translate, &table::FALLBACK_CHAIN_TRANSLATE),
    Role::Speech => (ModelRole::Speech, &table::FALLBACK_CHAIN_SPEECH),
    Role::Dictation => (ModelRole::Dictation, &table::FALLBACK_CHAIN_DICTATION),
  }
}

fn fallback_chain(value: &Value) -> FallbackChain {
  value.as_array().map_or(FallbackChain::Unset, |items| {
    FallbackChain::Explicit(
      items
        .iter()
        .filter_map(Value::as_str)
        .map(str::trim)
        .filter(|selector| !selector.is_empty())
        .map(str::to_owned)
        .collect(),
    )
  })
}

#[must_use]
pub fn role_settings(cvars: &Cvars, role: Role) -> RoleSettings {
  let (model_role, fallback) = role_decls(role);
  RoleSettings {
    primary: role_model(cvars, model_role).selector.unwrap_or_default(),
    fallback: fallback_chain(&cvars.value(fallback)),
  }
}

#[must_use]
pub fn engine_options(cvars: &Cvars) -> EngineOptions {
  EngineOptions {
    device: cvars
      .optional_text(&table::PROVIDERS_TINY_MODEL_DEVICE)
      .as_deref()
      .map_or(Device::Cpu, Device::parse),
    dtype: cvars
      .optional_text(&table::PROVIDERS_TINY_MODEL_DTYPE)
      .unwrap_or_default(),
    runtime_library: cvars
      .optional_text(&table::PROVIDERS_TINY_RUNTIME_LIBRARY)
      .map_or_default(PathBuf::from),
  }
}

#[must_use]
pub fn titles_enabled(cvars: &Cvars) -> bool {
  cvars.bool(&table::TITLES_GENERATE)
}

#[must_use]
pub fn local_voice(cvars: &Cvars) -> String {
  cvars
    .optional_text(&table::TTS_LOCAL_VOICE)
    .unwrap_or_else(|| "af_heart".to_owned())
}

#[must_use]
pub fn resolve_with(
  role: Role,
  settings: &RoleSettings,
  session_model: &str,
  installed: impl Fn(&CatalogModel) -> bool,
) -> Pick<Candidate> {
  let chain = eukhe_tiny::chain(role, settings, session_model);
  let available: Vec<Candidate> = chain
    .iter()
    .filter(|candidate| match candidate {
      Candidate::Local(_) => candidate.local_model().is_some_and(&installed),
      Candidate::Remote(selector) => !session_model.is_empty() && selector == session_model,
    })
    .cloned()
    .collect();
  match eukhe_tiny::pick(&chain, &available) {
    Pick::Use(candidate) => Pick::Use(candidate.clone()),
    Pick::Unavailable => Pick::Unavailable,
  }
}

#[must_use]
pub fn resolve(
  role: Role,
  settings: &RoleSettings,
  home: &TinyHome,
  session_model: &str,
) -> Pick<Candidate> {
  resolve_with(role, settings, session_model, |model| {
    eukhe_tiny::installed(home, model)
  })
}

#[must_use]
pub fn model_selector(model: &Model) -> String {
  format!("{}/{}", model.provider, model.id)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoleUnavailable {
  pub role: Role,
  pub chain: Vec<Candidate>,
}

impl RoleUnavailable {
  #[must_use]
  pub fn new(role: Role, settings: &RoleSettings, session_model: &str) -> Self {
    Self {
      role,
      chain: eukhe_tiny::chain(role, settings, session_model),
    }
  }
}

fn candidate_text(candidate: &Candidate) -> String {
  if let Candidate::Local(id) = candidate {
    format!("{}{id}", eukhe_tiny::LOCAL_PREFIX)
  } else {
    let Candidate::Remote(selector) = candidate else {
      unreachable!("a candidate is local or remote");
    };
    selector.clone()
  }
}

impl fmt::Display for RoleUnavailable {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    let role = self.role.id();
    if self.chain.is_empty() {
      return write!(
        f,
        "no model for the {role} role: set modelRoles.{role} (or \
                 retry.fallbackChains.{role}); list the local models with `eukhe tiny-models`"
      );
    }
    let chain: Vec<String> = self.chain.iter().map(candidate_text).collect();
    let local = self.chain.iter().find_map(|candidate| {
      if let Candidate::Local(id) = candidate {
        Some(id.as_str())
      } else {
        None
      }
    });
    write!(
      f,
      "no model of the {role} role is available (chain: {})",
      chain.join(", ")
    )?;
    if let Some(id) = local {
      write!(f, "; install one with `eukhe tiny-models download {id}`")
    } else {
      Ok(())
    }
  }
}

impl std::error::Error for RoleUnavailable {}

#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum RoleRunError {
  #[error("`local/{0}` is not a catalog model (see `eukhe tiny-models`)")]
  UnknownLocal(String),
  #[error(transparent)]
  Local(#[from] TinyError),
  #[error("{0} is not the session's model")]
  NoRemote(String),
  #[error("{0}")]
  Remote(String),
}

pub struct TextBackends<'a> {
  pub client: &'a TinyClient,
  pub models: Option<&'a Models>,
  pub session_model: Option<&'a Model>,
}

/// # Errors
#[tracing::instrument(skip_all, fields(candidate = ?candidate))]
pub async fn run_text(
  candidate: &Candidate,
  request: ChatRequest,
  backends: &TextBackends<'_>,
) -> Result<String, RoleRunError> {
  match candidate {
    Candidate::Local(id) => {
      let Some(model) = candidate.local_model() else {
        return Err(::core::convert::Into::into(RoleRunError::UnknownLocal(
          id.clone(),
        )));
      };
      Ok(backends.client.chat(model, request).await?.text)
    }
    Candidate::Remote(selector) => {
      let (Some(models), Some(model)) = (
        backends.models,
        backends
          .session_model
          .filter(|model| model_selector(model) == *selector),
      ) else {
        return Err(RoleRunError::NoRemote(selector.clone()));
      };
      run_remote(models, model, &request).await
    }
  }
}

#[tracing::instrument(skip_all, fields(model = %model.id))]
async fn run_remote(
  models: &Models,
  model: &Model,
  request: &ChatRequest,
) -> Result<String, RoleRunError> {
  let mut system = Vec::new();
  let mut messages = Vec::new();
  for message in &request.messages {
    match message.role {
      ChatRole::System => system.push(message.content.clone()),
      ChatRole::User => messages.push(Message::User(UserMessage {
        content: UserContent::Text(message.content.clone()),
        timestamp: 0,
      })),
      ChatRole::Assistant => messages.push(Message::User(UserMessage {
        content: UserContent::Text(format!("(assistant) {}", message.content)),
        timestamp: 0,
      })),
    }
  }
  let context = PiContext {
    system_prompt: (!system.is_empty()).then(|| system.join("\n\n")),
    messages,
    tools: None,
  };
  let options = SimpleStreamOptions {
    stream: StreamOptions {
      max_tokens: Some(u64::from(request.max_tokens).max(256)),
      ..StreamOptions::default()
    },
    ..SimpleStreamOptions::default()
  };
  let reply = models
    .complete_simple(model, context, ModelsSimpleStreamOptions::from(options))
    .await;
  match reply.stop_reason {
    StopReason::Error | StopReason::Aborted => {
      return Err(RoleRunError::Remote(
        reply
          .error_message
          .unwrap_or_else(|| "the provider request failed".to_owned()),
      ))
    }
    StopReason::Pending | StopReason::Deferred => {
      return Err(RoleRunError::Remote(
        "the provider request did not complete".to_owned(),
      ))
    }
    StopReason::Stop | StopReason::Length | StopReason::ToolUse => {}
  }
  let text = reply.content.content_text("");
  Ok(eukhe_tiny::remote_reply_text(request, &text))
}

/// # Errors
pub fn worker_exe() -> std::io::Result<PathBuf> {
  Ok(running_image(std::env::current_exe()?))
}

fn running_image(current: PathBuf) -> PathBuf {
  #[cfg(target_os = "linux")]
  if current
    .to_str()
    .is_some_and(|path| path.ends_with(" (deleted)"))
  {
    return PathBuf::from("/proc/self/exe");
  }
  current
}

#[must_use]
pub fn client(agent_dir: &Path, cvars: &Cvars, worker_exe: PathBuf) -> TinyClient {
  TinyClient::new(
    TinyHome::under(agent_dir),
    engine_options(cvars),
    worker_exe,
  )
}
