use eukhe_ai::models::Models;
use eukhe_tiny::{Pick, Role, TinyClient, TinyHome};
use eukhe_types::pi_ai::Model;

use super::{resolve, role_settings, run_text, titles_enabled, RoleRunError, TextBackends};
use crate::resources::settings::cvar::Cvars;

pub struct TitleRequest<'a> {
  pub first_message: &'a str,
  pub cvars: &'a Cvars,
  pub home: &'a TinyHome,
  pub client: &'a TinyClient,
  pub models: &'a Models,
  pub session_model: Option<&'a Model>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TitleOutcome {
  Titled(String),
  Disabled,
  Unavailable,
  Empty,
}

/// # Errors
#[tracing::instrument(skip_all)]
pub async fn generate_title(request: TitleRequest<'_>) -> Result<TitleOutcome, RoleRunError> {
  if !titles_enabled(request.cvars) {
    return Ok(TitleOutcome::Disabled);
  }
  if request.first_message.trim().is_empty() {
    return Ok(TitleOutcome::Empty);
  }
  let session_model = request.session_model.map_or_default(super::model_selector);
  let settings = role_settings(request.cvars, Role::Tiny);
  let Pick::Use(candidate) = resolve(Role::Tiny, &settings, request.home, &session_model) else {
    return Ok(TitleOutcome::Unavailable);
  };
  let backends = TextBackends {
    client: request.client,
    models: Some(request.models),
    session_model: request.session_model,
  };
  let reply = run_text(
    &candidate,
    eukhe_tiny::title_request(request.first_message),
    &backends,
  )
  .await?;
  Ok(if let Some(title) = eukhe_tiny::normalize_title(&reply) {
    TitleOutcome::Titled(title)
  } else {
    TitleOutcome::Empty
  })
}
