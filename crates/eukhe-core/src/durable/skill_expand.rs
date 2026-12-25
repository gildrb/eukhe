use std::path::Path;
use std::sync::Arc;

use eukhe_chord::context::Context;
use eukhe_durable::harness::define::{define_extension, hook};
use eukhe_durable::harness::types::{
  Extension, GenerationHooks, HookApi, HookRegistration, RequestMessages,
};
use eukhe_durable::harness::GENERATION_TASK;
use eukhe_durable::session::SessionError;
use eukhe_types::pi_ai::{Message, UserContent, UserMessage};
use eukhe_types::slash_commands::expand_skill_invocations;
use futures::FutureExt;

use super::claims::Claims;
use super::deps::HostDeps;
use crate::resources::LoadedResources;
use crate::skills::{skill_block, Skill};

/// Registered even when the session has no skills.
pub(crate) fn extension(deps: &Arc<HostDeps>) -> Arc<Extension> {
  define_extension(Extension {
    hooks: vec![hook_registration(
      Arc::clone(&deps.resources),
      Arc::clone(&deps.claims),
      &deps.cwd,
    )],
    ..Extension::named("eukhe.skill-expand")
  })
}

fn expand_user(message: &Message, skills: &[Skill]) -> Option<Message> {
  let Message::User(user) = message else {
    return None;
  };
  let UserContent::Text(text) = &user.content else {
    return None;
  };
  let expanded = expand_skill_invocations(text, |name| {
    skills
      .iter()
      .find(|skill| skill.name == name)
      .and_then(skill_block)
  })?;
  Some(Message::User(UserMessage {
    content: UserContent::Text(expanded),
    timestamp: user.timestamp,
  }))
}

fn expand_request(
  mut request: RequestMessages,
  skills: &[Skill],
  notice: Option<String>,
) -> Option<RequestMessages> {
  let mut changed = false;
  if !skills.is_empty() {
    for message in &mut request.messages {
      if let Some(expanded) = expand_user(message, skills) {
        *message = Arc::new(expanded);
        changed = true;
      }
    }
  }
  // Keep tool calls and their results together and the cached prefix intact.
  if let Some(text) = notice {
    request.messages.push(Arc::new(Message::User(UserMessage {
      content: UserContent::Text(text),
      timestamp: 0,
    })));
    changed = true;
  }
  changed.then_some(request)
}

fn hook_registration(
  resources: Arc<LoadedResources>,
  claims: Arc<Claims>,
  cwd: &Path,
) -> HookRegistration {
  let cwd = Arc::<Path>::from(cwd);
  hook(
    &*GENERATION_TASK,
    GenerationHooks {
      before_request: Some(Arc::new(move |request, _api: &HookApi, _cx: &Context| {
        let request = request.clone();
        let resources = Arc::clone(&resources);
        let claims = Arc::clone(&claims);
        let cwd = Arc::clone(&cwd);
        async move {
          tokio::task::spawn_blocking(move || {
            // The notice is advisory. Writes still require a successful claim.
            let notice = claims.notice(&cwd).unwrap_or_else(|error| {
              tracing::warn!(%error, "could not read peer claims");
              None
            });
            expand_request(request, &resources.skills, notice)
          })
          .await
          .map_err(SessionError::other)
        }
        .boxed()
      })),
      ..GenerationHooks::default()
    },
  )
}

#[cfg(test)]
#[path = "skill_expand_tests.rs"]
mod tests;
