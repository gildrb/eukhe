use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock, PoisonError, Weak};

use eukhe_ai::models::Models;
use eukhe_durable::harness::define::{define_extension, section, shared_section};
use eukhe_durable::harness::types::{Extension, ModelRef, PromptInput};
use eukhe_durable::types::DocumentReader;
use eukhe_types::daemon::agent_tree::TreePlace;
use eukhe_types::pi_ai::Modality;
use futures::FutureExt;

use crate::execution::rlm::CustomNotice;
use crate::resources::skills::Skill;
use crate::session::deps::{HostDeps, OpenedSession};
use crate::session::memory::MemoryRole;
use crate::session::prompts::model_prompts::{
  load_model_prompts, model_prompt_error_text, MODEL_PROMPT_ERROR_CUSTOM_TYPE,
};
use crate::session::prompts::system_prompt::{
  system_prompt_segments, BuildSystemPromptOptions, PromptDay, PromptSegment, ShapeRole,
  SourcedPrompt, CLOSING_SEGMENT,
};

pub const PROMPT_EXTENSION: &str = "eukhe.prompt";
pub const CLOSING_EXTENSION: &str = "eukhe.closing";

pub const SECTION_KEYS: [&str; 12] = [
  "memory",
  "custom",
  "core",
  "usage",
  "opinionated",
  "model-prompts",
  "packages",
  "skills-inventory",
  "mcp-servers",
  "session-role",
  "additional-guidance",
  "appended-prompt",
];

pub const SHARED_SECTIONS: usize = 6;

pub const CLOSING_KEYS: [&str; 3] = [CLOSING_SEGMENT, "project-context", "environment"];

#[must_use]
pub fn root_prompt_tools() -> Vec<String> {
  eukhe_bend::rules::runners::registry()
    .into_iter()
    .map(|tool| tool.name)
    .collect()
}

struct SessionPrompt {
  custom_prompt: Option<SourcedPrompt>,
  context_files: Vec<(String, String)>,
  skills: Vec<Skill>,
  guidelines: Vec<String>,
  append_system_prompt: Vec<SourcedPrompt>,
  allow_recursion: Option<bool>,
  rlm_depth: u32,
  parent_agent: Option<String>,
  tree: Option<TreePlace>,
  daemonless: bool,
  generic_mcp_servers: Vec<String>,
  memory: Option<MemoryRole>,
  shape_role: ShapeRole,
  session_cwd: String,
  models: Models,
  agent_dir: PathBuf,
}

struct RequestPrompt {
  model: Option<ModelRef>,
  vision_capable: Option<bool>,
  tools: Vec<String>,
  cwd: String,
  day: PromptDay,
  segments: OnceLock<Vec<PromptSegment>>,
}

impl RequestPrompt {
  fn matches(&self, input: &PromptInput, cwd: &str, day: PromptDay) -> bool {
    self.day == day
      && self.cwd == cwd
      && self.model == input.agent.model
      && self
        .tools
        .iter()
        .eq(input.agent.tools.iter().map(|tool| &tool.name))
  }
}

struct CachedPrompt {
  reader: Weak<dyn DocumentReader>,
  request: Arc<RequestPrompt>,
}

struct PromptBuilder {
  session: SessionPrompt,
  cache: Mutex<Option<CachedPrompt>>,
}

impl PromptBuilder {
  fn request(&self, input: &PromptInput) -> Arc<RequestPrompt> {
    let agent = &input.agent;
    let cwd = agent.cwd.as_deref().unwrap_or(&self.session.session_cwd);
    let day = PromptDay::today();
    let reader = Arc::downgrade(&input.read);
    {
      let cache = self.cache.lock().unwrap_or_else(PoisonError::into_inner);
      if let Some(hit) = cache
        .as_ref()
        .filter(|hit| hit.reader.ptr_eq(&reader) && hit.request.matches(input, cwd, day))
      {
        return Arc::clone(&hit.request);
      }
    }
    let vision_capable = agent.model.as_ref().and_then(|model| {
      self
        .session
        .models
        .get_model(&model.provider, &model.model_id)
        .map(|found| found.input.contains(&Modality::Image))
    });
    let mut cache = self.cache.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(hit) = cache.as_mut().filter(|hit| {
      hit.request.vision_capable == vision_capable && hit.request.matches(input, cwd, day)
    }) {
      hit.reader = reader;
      return Arc::clone(&hit.request);
    }
    let request = Arc::new(RequestPrompt {
      model: agent.model.clone(),
      vision_capable,
      tools: agent.tools.iter().map(|tool| tool.name.clone()).collect(),
      cwd: cwd.to_owned(),
      day,
      segments: OnceLock::new(),
    });
    *cache = Some(CachedPrompt {
      reader,
      request: Arc::clone(&request),
    });
    request
  }

  fn segments(&self, request: &RequestPrompt) -> Vec<PromptSegment> {
    let model = request
      .model
      .as_ref()
      .map(|model| format!("{}/{}", model.provider, model.model_id));
    let model_prompts = load_model_prompts(model.as_deref(), &self.session.agent_dir);
    if !model_prompts.errors.is_empty() {
      tracing::warn!(
          errors = ?model_prompts.errors,
          "per-model system prompt additions not applied"
      );
    }
    system_prompt_segments(
      &self.options(request, model_prompts.extras.as_deref()),
      request.day,
    )
  }

  fn options<'a>(
    &'a self,
    request: &'a RequestPrompt,
    model_prompt_extras: Option<&'a str>,
  ) -> BuildSystemPromptOptions<'a> {
    let session = &self.session;
    BuildSystemPromptOptions {
      custom_prompt: session.custom_prompt.clone(),
      model_prompt_extras,
      vision_capable: request.vision_capable,
      selected_tools: Some(request.tools.iter().map(String::as_str).collect()),
      prompt_guidelines: Some(session.guidelines.clone()),
      append_system_prompt: session.append_system_prompt.clone(),
      cwd: request.cwd.clone(),
      context_files: session.context_files.clone(),
      skills: session.skills.clone(),
      allow_recursion: session.allow_recursion,
      rlm_depth: Some(session.rlm_depth),
      rlm_parent_agent: session.parent_agent.as_deref(),
      tree: session.tree.as_ref(),
      daemonless: session.daemonless,
      generic_mcp_servers: session.generic_mcp_servers.clone(),
      memory: session.memory,
      shape_role: session.shape_role,
    }
  }

  fn segment(&self, input: &PromptInput, key: &str) -> Option<String> {
    let request = self.request(input);
    request
      .segments
      .get_or_init(|| self.segments(&request))
      .iter()
      .find(|segment| segment.name == key)
      .map(|segment| segment.text.clone())
      .filter(|text| !text.is_empty())
  }
}

#[must_use]
pub fn extensions(deps: &Arc<HostDeps>) -> [Arc<Extension>; 2] {
  let builder = Arc::new(PromptBuilder {
    session: SessionPrompt {
      custom_prompt: deps.resources.system_prompt.clone(),
      context_files: deps
        .resources
        .agents_files
        .iter()
        .map(|file| (file.path.display().to_string(), file.content.clone()))
        .collect(),
      skills: deps.resources.skills.clone(),
      guidelines: deps.prompt.guidelines.clone(),
      append_system_prompt: deps.resources.append_system_prompt.clone(),
      allow_recursion: deps.prompt.allow_recursion,
      rlm_depth: deps.role.rlm_depth,
      parent_agent: deps
        .role
        .parent
        .as_ref()
        .and_then(|parent| parent.agent_name.clone()),
      tree: crate::orchestration::children::place_of(&deps.role, deps.shape),
      daemonless: deps.children.is_none(),
      generic_mcp_servers: deps.generic_mcp_servers.clone(),
      memory: deps.memory.as_ref().map(|_| deps.role.memory_role()),
      shape_role: if deps.shape == crate::session::deps::SessionShape::Main {
        ShapeRole::Main
      } else if deps.role.worker {
        ShapeRole::Worker
      } else {
        ShapeRole::Alone
      },
      session_cwd: deps.cwd.display().to_string(),
      models: deps.models.clone(),
      agent_dir: deps.agent_dir.clone(),
    },
    cache: Mutex::new(None),
  });
  report_model_prompt_errors(deps);
  let sections = |keys: &[&'static str], shared: usize| -> Vec<_> {
    keys
      .iter()
      .enumerate()
      .map(|(at, &key)| {
        let builder = Arc::clone(&builder);
        let render = move |input: &PromptInput, _cx: &eukhe_chord::context::Context| {
          futures::future::ready(Ok(builder.segment(input, key))).boxed()
        };
        if at < shared {
          shared_section(key, render)
        } else {
          section(key, render, Some(false))
        }
      })
      .collect()
  };
  let prompt = define_extension(Extension {
    name: PROMPT_EXTENSION.to_owned(),
    sections: sections(&SECTION_KEYS, SHARED_SECTIONS),
    ..Extension::default()
  });
  let mut closing = sections(&CLOSING_KEYS, 0);
  closing.push(crate::execution::autoresearch::prompt_section(deps));
  if deps.children.is_some() {
    closing.push(crate::orchestration::workflow::swarm::prompt(deps));
    closing.push(section(
      "child-activity",
      |input: &PromptInput, cx| {
        let reader = Arc::clone(&input.read);
        let conversation = input.conversation_id;
        let cx = cx.clone();
        async move {
          let activity = crate::orchestration::children::child_activity(reader.as_ref(), conversation, &cx).await?;
          let crate::orchestration::children::ChildActivity {
            running,
            queued,
            pending_reports,
            finished,
            ..
          } = activity;
          Ok((running + queued + pending_reports + finished > 0).then(|| {
            format!(
              "Direct agents: {running} running, {queued} queued, {pending_reports} finished with reports pending, {finished} other finished."
            )
          }))
        }
        .boxed()
      },
      None,
    ));
  }
  closing.push(crate::orchestration::jobs::running_jobs_section(deps));
  let closing = define_extension(Extension {
    name: CLOSING_EXTENSION.to_owned(),
    sections: closing,
    ..Extension::default()
  });
  [prompt, closing]
}

fn report_model_prompt_errors(deps: &Arc<HostDeps>) {
  let errors = load_model_prompts(None, &deps.agent_dir).errors;
  if errors.is_empty() {
    return;
  }
  let notice = CustomNotice::new(
    MODEL_PROMPT_ERROR_CUSTOM_TYPE,
    model_prompt_error_text(&errors),
    true,
    None,
  );
  deps.add_service(Box::new(move |opened: OpenedSession| {
    async move {
      tokio::spawn(async move {
        let cx = eukhe_chord::context::BACKGROUND_CONTEXT.clone();
        if let Err(error) = notice.submit(&opened.root, &cx).await {
          tracing::warn!(%error, "model prompt error notice not delivered");
        }
      });
      Ok(None)
    }
    .boxed()
  }));
}

#[cfg(test)]
mod budget_tests;
