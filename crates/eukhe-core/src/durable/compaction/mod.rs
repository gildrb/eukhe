mod autorefine;
pub mod auxiliary_model;
pub(crate) mod head;
pub mod ipython_state;
pub use head::compaction_summary_text;
mod observer;
mod summary;
pub(crate) mod summary_request;
#[cfg(test)]
mod tests;
pub mod utils;

use std::sync::Arc;

use eukhe_durable::harness::define::{define_extension, hook};
use eukhe_durable::harness::types::{CompactionHooks, Extension};
use eukhe_durable::harness::COMPACTION_TASK;

pub(crate) use super::HostDeps;

/// The extension name.
pub const COMPACTION_EXTENSION: &str = "eukhe.compaction";

/// What the `eukhe.compaction` extension shares between its hook and its
/// observer: the session's [`HostDeps`] and the compact-trigger auto-refine
/// state.
pub(crate) struct CompactionRuntime {
  pub(crate) deps: Arc<HostDeps>,
  pub(crate) autorefine: autorefine::AutoRefineState,
}

/// The `eukhe.compaction` extension of a session: the `before_compact`
/// hook over the built-in compaction task and the post-commit observer
/// started at open.
#[must_use]
pub fn extension(deps: &Arc<HostDeps>) -> Arc<Extension> {
  let runtime = Arc::new(CompactionRuntime {
    deps: Arc::clone(deps),
    autorefine: autorefine::AutoRefineState::default(),
  });
  let observer_runtime = Arc::clone(&runtime);
  deps.add_service(Box::new(move |opened| {
    observer::start(observer_runtime, opened)
  }));
  define_extension(Extension {
    hooks: vec![hook(
      &*COMPACTION_TASK,
      CompactionHooks {
        before_compact: Some(summary::before_compact_hook(&runtime)),
      },
    )],
    ..Extension::named(COMPACTION_EXTENSION)
  })
}
