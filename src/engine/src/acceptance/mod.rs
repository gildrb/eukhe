mod command;
mod defaults;
mod delivery;
mod discovery;
mod docs;
mod evidence;
mod host;
mod ops;
mod ran;
mod report;
mod strength;
mod verifier;
mod watch;
mod workspace;

#[cfg(test)]
mod tests;

use std::sync::{Arc, Weak};

use eukhe_durable::harness::define::define_extension;
use eukhe_durable::harness::types::Extension;

pub(crate) use command::{bend_check, parse_accept_command, AcceptCommand, ACCEPT_USAGE};
pub use command::{format_acceptance_status, uncertified_line};
pub use delivery::delivery_evidence;
#[cfg(test)]
pub(crate) use docs::ACCEPTANCE_DOC;
pub use evidence::{Judge, JudgeQuestion, JudgeReply, JudgeRequest};
pub(crate) use ops::{
  acceptance_report, acceptance_state, autonomous_checks, checks_at, missing_requirement,
  protected_files, set_acceptance, AnswerChecks,
};
pub use ops::{seed_acceptance, AcceptanceReport};
#[cfg(test)]
pub(crate) use ran::ran_commands;
pub(crate) use report::{answer_judge, read_work_left};
pub use report::{read_final_answer, session_judge, AnswerReading};
pub(crate) use verifier::describe;
pub use watch::{watch_acceptance_updates, AcceptanceUpdates};

use self::evidence::Gatherer;
pub(crate) use self::evidence::{read_answer, ModelJudge};
#[cfg(test)]
pub(crate) use self::strength::{AttackProbe, Measurement, Probe};
pub(crate) use self::strength::{Attacker, Breaker};
use self::strength::{ModelAttacker, MutantBreaker};
use self::verifier::Verifier;
pub(crate) use self::workspace::workspace_files;
use crate::orchestration::autonomous::config::{GateCommandRunner, ShellGateRunner};
use crate::session::HostDeps;
use crate::session::{HarnessCell, HostRequestRegistry};

pub const ACCEPTANCE_EXTENSION: &str = "eukhe.acceptance";

pub const ACCEPTANCE_CUSTOM_TYPE: &str = "eukhe.acceptance";

#[must_use]
pub fn extension(deps: &Arc<HostDeps>) -> Arc<Extension> {
  let judge: Arc<dyn Judge> = Arc::new(ModelJudge {
    harness: deps.harness.clone(),
    models: deps.models.clone(),
  });
  acceptance_extension(
    deps.harness.clone(),
    Services {
      runner: Arc::new(ShellGateRunner::new(deps.cwd.clone())),
      judge: Arc::clone(&judge),
      breaker: Arc::new(MutantBreaker {
        budget: Arc::clone(&deps.budget),
      }),
      attacker: Arc::new(ModelAttacker {
        budget: Arc::clone(&deps.budget),
        judge,
      }),
    },
    deps.cwd.clone(),
    &deps.host_requests,
    Some(Arc::downgrade(deps)),
  )
}

pub(crate) struct Services {
  pub(crate) runner: Arc<dyn GateCommandRunner>,
  pub(crate) judge: Arc<dyn Judge>,
  pub(crate) breaker: Arc<dyn Breaker>,
  pub(crate) attacker: Arc<dyn Attacker>,
}

pub(crate) fn acceptance_extension(
  harness: HarnessCell,
  services: Services,
  cwd: std::path::PathBuf,
  host_requests: &HostRequestRegistry,
  deps: Option<Weak<HostDeps>>,
) -> Arc<Extension> {
  host::register_host_requests(&harness, cwd.clone(), host_requests);
  let verifier = Verifier {
    harness: harness.clone(),
    gatherer: Gatherer {
      harness,
      deps: deps.clone(),
      runner: services.runner,
      judge: services.judge,
      cwd,
    },
    breaker: services.breaker,
    attacker: services.attacker,
    deps,
  };
  define_extension(Extension {
    name: ACCEPTANCE_EXTENSION.to_owned(),
    hooks: vec![
      verifier::generation_hooks(&verifier),
      defaults::tool_hook(&verifier),
    ],
    ..Extension::default()
  })
}
