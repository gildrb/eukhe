use std::sync::Arc;

use eukhe_chord::context::Context;
use futures::future::BoxFuture;

use super::types::{
  Extension, HookRegistration, PromptInput, PromptSection, ToolRegistration, Wrap,
};
use crate::session::SessionResult;
use crate::tasks::{Task, TaskValue};

#[must_use]
pub fn define_extension(extension: Extension) -> Arc<Extension> {
  Arc::new(extension)
}

#[must_use]
pub fn define_tool(tool: ToolRegistration) -> Arc<ToolRegistration> {
  Arc::new(tool)
}

pub fn section<F>(key: impl Into<String>, render: F, tag: Option<bool>) -> Arc<PromptSection>
where
  F: Fn(&PromptInput, &Context) -> BoxFuture<'static, SessionResult<Option<String>>>
    + Send
    + Sync
    + 'static,
{
  Arc::new(PromptSection {
    key: key.into(),
    render: Arc::new(render),
    tag,
    shared: false,
  })
}

pub fn shared_section<F>(key: impl Into<String>, render: F) -> Arc<PromptSection>
where
  F: Fn(&PromptInput, &Context) -> BoxFuture<'static, SessionResult<Option<String>>>
    + Send
    + Sync
    + 'static,
{
  Arc::new(PromptSection {
    key: key.into(),
    render: Arc::new(render),
    tag: Some(false),
    shared: true,
  })
}

#[must_use]
pub fn hook<I, S, R, H>(task: &Task<I, S, R, H>, handlers: H) -> HookRegistration
where
  I: TaskValue,
  S: TaskValue,
  R: TaskValue,
  H: Send + Sync + 'static,
{
  HookRegistration {
    task: task.definition().name().to_owned(),
    handlers: Arc::new(handlers),
  }
}

pub fn wrap_tool<F>(tool: &ToolRegistration, wrapper: F) -> Wrap
where
  F: Fn(&Arc<ToolRegistration>) -> SessionResult<Arc<ToolRegistration>> + Send + Sync + 'static,
{
  Wrap::Tool {
    tool: tool.name.clone(),
    wrap: Arc::new(wrapper),
  }
}

pub fn wrap_section<F>(key: impl Into<String>, wrapper: F) -> Wrap
where
  F: Fn(&Arc<PromptSection>) -> SessionResult<Arc<PromptSection>> + Send + Sync + 'static,
{
  Wrap::Section {
    section: key.into(),
    wrap: Arc::new(wrapper),
  }
}
