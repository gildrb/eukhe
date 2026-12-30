pub mod config;
mod docs;
mod hooks;
mod host;
mod ops;
mod run;

#[cfg(test)]
pub(crate) mod tests;

use std::sync::Arc;

use eukhe_durable::harness::define::define_extension;
use eukhe_durable::harness::types::{Extension, HookRegistration};

pub use docs::AUTONOMOUS_DOC;
pub(crate) use docs::{open_doc, read_doc, write_doc};
pub use ops::budget_report;
pub(crate) use ops::{
  continuation_held, conversation_of, input_queued_at_commit, run_input, user_input_queued,
};
pub(crate) use run::set_internal_autonomous;
pub use run::{
  autonomous_state, configure_autonomous, set_autonomous, set_run_limits, AutonomousChange,
  AutonomousDocState,
};

use self::host::{register_host_requests, AutonomousHost};
use crate::acceptance::{answer_judge, Judge};
use crate::budget::BudgetGate;
use crate::orchestration::directors::{pending_work_hook, DirectorLimits};
use crate::session::HostDeps;
use crate::session::{HarnessCell, HostRequestRegistry};

pub const AUTONOMOUS_EXTENSION: &str = "eukhe.autonomous";

#[must_use]
pub fn extension(deps: &Arc<HostDeps>) -> Arc<Extension> {
  crate::execution::autoresearch::register_host_requests(deps);
  let settings = Arc::clone(&deps.settings);
  autonomous_extension(
    deps.harness.clone(),
    Arc::clone(&deps.budget),
    Arc::new(move || DirectorLimits::of(settings.manager().settings())),
    answer_judge(deps.harness.clone(), deps.models.clone()),
    &deps.host_requests,
    vec![pending_work_hook(deps)],
  )
}

pub(crate) fn autonomous_extension(
  harness: HarnessCell,
  budget: Arc<BudgetGate>,
  limits: Arc<dyn Fn() -> DirectorLimits + Send + Sync>,
  judge: Arc<dyn Judge>,
  host_requests: &HostRequestRegistry,
  beside: Vec<HookRegistration>,
) -> Arc<Extension> {
  let host = AutonomousHost {
    harness,
    budget,
    limits,
    judge,
    work: Arc::default(),
  };
  register_host_requests(&host, host_requests);
  let mut hooks = vec![hooks::generation_hooks(&host)];
  hooks.extend(beside);
  define_extension(Extension {
    name: AUTONOMOUS_EXTENSION.to_owned(),
    hooks,
    ..Extension::default()
  })
}
