mod contract;
mod probe;
mod requests;
mod seen_log;
#[cfg(test)]
mod seen_tests;
mod ssh;
mod tool;
mod urls;

use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicU64;
use std::sync::{Arc, Weak};

use eukhe_chord::context::Context;
use eukhe_docs::Documents;
use eukhe_durable::harness::define::define_extension;
use eukhe_durable::harness::types::{Extension, ToolExecutionApi};

use self::contract::Function;
pub(crate) use self::contract::{EDIT_ALIASES, PATH_ALIASES, WRITE_ALIASES};
use crate::execution::claims::Claims;
use crate::execution::path_policy::{call_policy, session_policy, DocumentsGate, EditorAsk};
use crate::resources::LoadedResources;
use crate::session::memory::Memory;
use crate::session::settings::EukheSettings;
use crate::session::HostDeps;

pub const DOCUMENTS_EXTENSION: &str = "eukhe.documents";

pub const EDIT_TOOL_NAME: &str = Function::Edit.identity().name;

pub(crate) struct DocumentsHost {
  documents: Documents,
  claims: Arc<Claims>,
  workspace: PathBuf,
  resources: Arc<LoadedResources>,
  memory: Option<Memory>,
  deps: Weak<HostDeps>,
  gate: GateInputs,
}

pub(crate) struct GateInputs {
  pub(crate) agent_dir: PathBuf,
  pub(crate) settings: Arc<EukheSettings>,
}

impl DocumentsHost {
  async fn gate(
    &self,
    workspace: &Path,
    api: Option<&dyn ToolExecutionApi>,
    cx: &Context,
  ) -> DocumentsGate {
    let conversation = api.map(ToolExecutionApi::conversation_id);
    let deps = self.deps.upgrade();
    let policy = if let Some(deps) = &deps {
      call_policy(deps, conversation, workspace, cx).await
    } else {
      session_policy(&self.gate.agent_dir, &self.gate.settings, workspace, &[])
    };
    let editor = deps
      .and_then(|deps| deps.editor_permission.clone())
      .map(|sink| {
        let call = api.map(|api| api.call_id().to_owned());
        EditorAsk {
          sink,
          prefix: call
            .clone()
            .unwrap_or_else(|| format!("fs-{}", uuid::Uuid::new_v4().simple())),
          call,
          asked: AtomicU64::new(0),
          runtime: tokio::runtime::Handle::current(),
        }
      });
    DocumentsGate { policy, editor }
  }
}

#[must_use]
pub fn extension(deps: &Arc<HostDeps>) -> Arc<Extension> {
  let lock_dir = deps.agent_dir.join("locks");
  let home = eukhe_platform::home_dir();
  let documents = if let Some(dir) = &deps.storage_dir {
    Documents::journaled(lock_dir, home, Arc::new(seen_log::SeenLog::in_storage(dir)))
  } else {
    Documents::new(lock_dir, home)
  };
  let host = Arc::new(DocumentsHost {
    documents,
    claims: Arc::clone(&deps.claims),
    workspace: deps.cwd.clone(),
    resources: Arc::clone(&deps.resources),
    memory: deps.memory.clone(),
    deps: Arc::downgrade(deps),
    gate: GateInputs {
      agent_dir: deps.agent_dir.clone(),
      settings: Arc::clone(&deps.settings),
    },
  });
  requests::register(&deps.host_requests, &host);
  define_extension(Extension {
    tools: Function::ALL
      .into_iter()
      .map(|function| tool::document_tool(function, &host, deps))
      .collect(),
    ..Extension::named(DOCUMENTS_EXTENSION)
  })
}
