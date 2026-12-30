use std::collections::{BTreeMap, HashSet};
use std::path::PathBuf;
use std::sync::{Mutex, PoisonError};

use eukhe_ai::models::Models;
use eukhe_bend::wire::{Reader, Writer, NAT_MAX};
use eukhe_bend::{Entry, WireError};
use eukhe_chord::context::Context;
use eukhe_durable::harness::Conversation;
use eukhe_types::model_roles::ModelRole;
use eukhe_types::pi_ai::Model;

use crate::providers::models::resolver::{canonical_match, model_key};
use crate::providers::models::roles::{role_model, RoleSource};

pub const AUXILIARY_MODEL_NOTICE_CUSTOM_TYPE: &str = "eukhe.auxiliary_model";

#[derive(Debug, Clone)]
pub struct AuxiliaryModelContext {
  pub cwd: PathBuf,
  pub agent_dir: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AuxiliarySelector {
  Unset,
  SessionModel,
  Other(String),
}

impl AuxiliarySelector {
  #[must_use]
  pub fn of(setting: Option<&str>, session_provider: &str, session_model_id: &str) -> Self {
    let Some(selector) = setting
      .map(|selector| selector.trim().to_lowercase())
      .filter(|selector| !selector.is_empty())
    else {
      return Self::Unset;
    };
    if canonical_match((session_provider, session_model_id), &selector) {
      Self::SessionModel
    } else {
      Self::Other(selector)
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FallbackReason {
  NotAllowed = 0,
  ModelListFailed = 1,
  NotFound = 2,
  NoKey = 3,
  NotInSession = 4,
  WindowTooSmall = 5,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found<T> {
  pub model: T,
  pub context_window: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AuxiliaryRoute<T> {
  Session,
  Routed(T),
  Fallback {
    selector: String,
    reason: FallbackReason,
  },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Gate<'a> {
  Session,
  Fallback(&'a str, FallbackReason),
  Lookup(&'a str),
}

/// The fallback reasons in their wire order and their model-facing
/// explanations, one row per variant.
const FALLBACK_REASONS: [(FallbackReason, &str); 6] = [
  (
    FallbackReason::NotAllowed,
    "allowedModels does not include it",
  ),
  (
    FallbackReason::ModelListFailed,
    "the list of available models could not be read",
  ),
  (
    FallbackReason::NotFound,
    "no model with a configured key has this name",
  ),
  (FallbackReason::NoKey, "its API key could not be found"),
  (
    FallbackReason::NotInSession,
    "the session's model list does not include it",
  ),
  (
    FallbackReason::WindowTooSmall,
    "its context window is too small for the request",
  ),
];

/// The fallback key of a reply (`p`, `s`, `r`); the purpose and the
/// selector are the opaque 0 the requests send.
fn read_reason(reader: &mut Reader<'_>) -> Result<FallbackReason, WireError> {
  reader.nat()?;
  reader.nat()?;
  let index = usize::try_from(reader.nat()?).ok();
  let Some(reason) = index
    .and_then(|index| FALLBACK_REASONS.get(index))
    .map(|(reason, _)| *reason)
  else {
    return Err(WireError::Malformed {
      at: 0,
      expected: "a fallback reason",
    });
  };
  Ok(reason)
}

/// # Panics
fn gate<'a>(selector: &'a AuxiliarySelector, allowlist: Option<&[String]>) -> Gate<'a> {
  let mut request = Writer::new();
  request.tag(0).nat(0);
  let name = match selector {
    AuxiliarySelector::Unset => {
      request.tag(0).bool(true);
      None
    }
    AuxiliarySelector::SessionModel => {
      request.tag(1).bool(true);
      None
    }
    AuxiliarySelector::Other(name) => {
      let allowed =
        allowlist.is_none_or(|list| crate::providers::models::model_allowed(name, list));
      request.tag(2).nat(0).bool(allowed);
      Some(name.as_str())
    }
  };
  Entry::AuxFallback.evaluate(&mut request, |reader| {
    let out_of_shape = || WireError::Malformed {
      at: 0,
      expected: "a gate of the selector",
    };
    let decided = match (reader.tag_of(2, "a gate")?, name) {
      (0, name) => match (reader.tag_of(3, "a route")?, name) {
        (0, None) => Gate::Session,
        (2, Some(name)) => Gate::Fallback(name, read_reason(reader)?),
        (_route, _) => return Err(out_of_shape()),
      },
      (1, Some(name)) => {
        reader.nat()?;
        reader.nat()?;
        Gate::Lookup(name)
      }
      (_gate, _) => return Err(out_of_shape()),
    };
    Ok(decided)
  })
}

/// # Panics
pub(crate) fn settle<T>(
  found: Result<Found<T>, FallbackReason>,
  required_context_tokens: Option<u64>,
) -> Result<T, FallbackReason> {
  let mut request = Writer::new();
  request.tag(1).tag(1).nat(0).nat(0);
  match &found {
    Err(reason) => {
      request.tag(0).nat(*reason as u64);
    }
    Ok(found) => {
      request.tag(1).nat(found.context_window.min(NAT_MAX));
    }
  }
  request.nat(required_context_tokens.unwrap_or(0).min(NAT_MAX));
  Entry::AuxFallback.evaluate(&mut request, |reader| {
    match (reader.tag_of(3, "a route")?, found) {
      (1, Ok(found)) => Ok(Ok(found.model)),
      (2, _) => Ok(Err(read_reason(reader)?)),
      (_route, _) => Err(WireError::Malformed {
        at: 0,
        expected: "the route of a looked-up selector",
      }),
    }
  })
}

pub fn decide_auxiliary_route<T>(
  selector: &AuxiliarySelector,
  allowlist: Option<&[String]>,
  required_context_tokens: impl FnOnce(&T) -> Option<u64>,
  find: impl FnOnce(&str) -> Result<Found<T>, FallbackReason>,
) -> AuxiliaryRoute<T> {
  let (name, reason) = match gate(selector, allowlist) {
    Gate::Session => return AuxiliaryRoute::Session,
    Gate::Fallback(name, reason) => (name, reason),
    Gate::Lookup(name) => {
      let found = find(name);
      let required = found
        .as_ref()
        .ok()
        .and_then(|found| required_context_tokens(&found.model));
      match settle(found, required) {
        Ok(model) => return AuxiliaryRoute::Routed(model),
        Err(reason) => (name, reason),
      }
    }
  };
  AuxiliaryRoute::Fallback {
    selector: name.to_owned(),
    reason,
  }
}

#[derive(Debug, Default)]
pub struct AuxiliaryNotices {
  shown: Mutex<HashSet<(String, String, FallbackReason)>>,
}

impl AuxiliaryNotices {
  pub fn take<T>(
    &self,
    purpose: &str,
    route: &AuxiliaryRoute<T>,
    session_model: &str,
    source: RoleSource,
  ) -> Option<String> {
    let AuxiliaryRoute::Fallback { selector, reason } = route else {
      return None;
    };
    let fresh = self
      .shown
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .insert((purpose.to_owned(), selector.clone(), *reason));
    if !fresh {
      return None;
    }
    let why = FALLBACK_REASONS[*reason as usize].1;
    // A fallback needs a selector, so `Default` (no selector) never
    // reaches here; it reads as the role's own setting.
    let named = if matches!(source, RoleSource::All) {
      format!("The all-roles model \"{selector}\" (modelRoles.all)")
    } else {
      format!("The auxiliaryModel setting \"{selector}\"")
    };
    Some(format!(
      "{named} was not used for the {purpose}: {why}. The session model {session_model} ran it."
    ))
  }
}

pub async fn show_auxiliary_notice(conversation: &Conversation, text: String, cx: &Context) {
  show_notice_row(conversation, AUXILIARY_MODEL_NOTICE_CUSTOM_TYPE, text, cx).await;
}

#[tracing::instrument(skip_all, fields(custom_type = %custom_type))]
pub(crate) async fn show_notice_row(
  conversation: &Conversation,
  custom_type: &str,
  text: String,
  cx: &Context,
) {
  let notice = crate::execution::rlm::CustomNotice::new(custom_type, text, true, None);
  if let Err(error) = notice.submit(conversation, cx).await {
    tracing::warn!(%error, custom_type, "notice row not delivered");
  }
}

#[derive(Debug, Clone)]
pub struct AuxiliaryResolution {
  pub model: Model,
  pub api_key: Option<String>,
  pub headers: Option<BTreeMap<String, String>>,
  pub notice: Option<String>,
}

#[must_use]
pub fn resolve_auxiliary_model(
  context: &AuxiliaryModelContext,
  models: &Models,
  notices: &AuxiliaryNotices,
  purpose: &str,
  session_model: &Model,
  required_context_tokens: impl FnOnce(&Model) -> Option<u64>,
) -> AuxiliaryResolution {
  let settings =
    crate::resources::settings::SettingsManager::create(&context.cwd, &context.agent_dir);
  let role = role_model(settings.cvars(), ModelRole::Auxiliary);
  let selector = AuxiliarySelector::of(
    role.selector.as_deref(),
    session_model.provider.as_str(),
    &session_model.id,
  );
  let auth = crate::providers::auth::AuthStorage::create(&context.agent_dir);
  let mut registry =
    crate::providers::models::ModelRegistry::create(auth, context.agent_dir.join("models.json"));
  let route = decide_auxiliary_route(
    &selector,
    settings.get_allowed_models().as_deref(),
    |(model, _, _): &(Model, Option<String>, Option<BTreeMap<String, String>>)| {
      required_context_tokens(model)
    },
    |selector| {
      let Some(model) = registry
        .get_rlm_searchable_models()
        .into_iter()
        .find(|model| canonical_match(model_key(model), selector))
        .cloned()
      else {
        return Err(FallbackReason::NotFound);
      };
      let resolved = registry.get_api_key_and_headers(&model);
      if !resolved.ok {
        return Err(FallbackReason::NoKey);
      }
      let Some(served) = models.get_model(&model.provider, &model.id) else {
        return Err(FallbackReason::NotInSession);
      };
      Ok(Found {
        context_window: model.context_window,
        model: (served, resolved.api_key, resolved.headers),
      })
    },
  );
  let notice = notices.take(
    purpose,
    &route,
    &format!("{}/{}", session_model.provider, session_model.id),
    role.source,
  );
  match route {
    AuxiliaryRoute::Routed((model, api_key, headers)) => AuxiliaryResolution {
      model,
      api_key,
      headers,
      notice,
    },
    AuxiliaryRoute::Session | AuxiliaryRoute::Fallback { .. } => {
      let legacy = crate::execution::rlm::refine::legacy_model(session_model);
      AuxiliaryResolution {
        model: session_model.clone(),
        api_key: None,
        headers: registry.get_api_key_and_headers(&legacy).headers,
        notice,
      }
    }
  }
}

#[cfg(test)]
mod tests;
