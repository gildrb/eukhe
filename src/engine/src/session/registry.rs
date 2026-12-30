use std::sync::Arc;

use eukhe_bend::rules::runners::{self, ChatMemory};
use eukhe_durable::harness::define::{define_extension, hook};
use eukhe_durable::harness::registry::{create_registry, Registry};
use eukhe_durable::harness::types::{Extension, GenerationHooks, ToolRegistration};
use eukhe_durable::harness::GENERATION_TASK;
use eukhe_durable::session::SessionResult;
use eukhe_types::budget::{BudgetPhase, RunKind};
use eukhe_types::daemon::agent_tree::TreeRole;

use crate::session::deps::{HostDeps, SessionHost, SessionShape};
use crate::storage::main_conversation::main_conversation_id;
use crate::{
  execution::{codemode, documents, rlm, shell, skill_expand, tool_contract, tool_surface},
  orchestration::{autonomous, children, directors, optchat, workflow},
  session::context::compaction,
  session::{prompt, retry_outcome, settings},
  {acceptance, budget},
};

/// # Errors
pub fn create_eukhe_registry(deps: &Arc<HostDeps>) -> SessionResult<Registry> {
  let registry = create_registry();
  let help_leaf = deps
    .role
    .tree
    .as_ref()
    .is_some_and(|place| place.role == TreeRole::Help);
  let offered: Option<Vec<String>> = match (deps.shape, help_leaf) {
    (_, true) => Some(
      ["read", "grep", "glob", "workflow"]
        .into_iter()
        .map(str::to_owned)
        .collect(),
    ),
    (SessionShape::Single, false) => None,
    (SessionShape::Main, false) => {
      let chat = if deps.memory.is_some() {
        ChatMemory::On
      } else {
        ChatMemory::Off
      };
      Some(
        runners::main_roster(chat)
          .into_iter()
          .map(|tool| tool.name)
          .collect(),
      )
    }
  };
  let install = |extension: Arc<Extension>| {
    let tools = extension
      .tools
      .iter()
      .filter(|tool| {
        offered
          .as_ref()
          .is_none_or(|names| names.contains(&tool.name))
      })
      .map(|tool| {
        Arc::new(ToolRegistration {
          parameters: tool_contract::build(&tool.parameters),
          execute: deps.budget.wrap_tool(&tool.name, Arc::clone(&tool.execute)),
          ..(**tool).clone()
        })
      })
      .collect();
    registry.install(Arc::new(Extension {
      tools,
      ..(*extension).clone()
    }))
  };
  let [prompt_extension, closing_extension] = prompt::extensions(deps);
  install(prompt_extension)?;
  if deps.host == SessionHost::Resident
    && deps.role.is_root()
    && !deps.role.worker
    && matches!(
      deps.budget.run_kind(),
      Some(RunKind::Interactive | RunKind::Headless)
    )
  {
    let budget = Arc::clone(&deps.budget);
    let reports = budget.watch();
    let replies = GenerationHooks {
      visible_replies: Some(Arc::new(move |api, cx| {
        let active = !budget.final_answer_delivered()
          && reports.borrow().as_ref().is_none_or(|report| {
            report.phase == BudgetPhase::Working
              && matches!(
                report.kind,
                None | Some(RunKind::Interactive | RunKind::Headless)
              )
          });
        let (api, cx) = (api.clone(), cx.clone());
        Box::pin(async move {
          Ok(active && main_conversation_id(&api, &cx).await? == api.conversation_id())
        })
      })),
      ..GenerationHooks::default()
    };
    install(define_extension(Extension {
      name: "eukhe.visible-replies".to_owned(),
      hooks: vec![hook(&*GENERATION_TASK, replies)],
      ..Extension::default()
    }))?;
  }
  install(settings::extension(deps))?;
  install(skill_expand::extension(deps))?;
  install(crate::orchestration::stream_rules::extension(deps))?;
  if let Some(snapshots) = &deps.turn_snapshots {
    install(crate::storage::undo::extension(deps, snapshots))?;
  }
  install(rlm::extension(deps))?;
  install(compaction::extension(deps))?;
  install(retry_outcome::extension(deps))?;
  install(optchat::extension(deps))?;
  install(crate::orchestration::loop_mode::extension(deps))?;
  install(acceptance::extension(deps))?;
  install(autonomous::extension(deps))?;
  install(directors::work_left_extension(deps))?;
  install(children::extension(deps))?;
  install(budget::extension(deps))?;
  install(workflow::extension(deps))?;
  install(documents::extension(deps))?;
  install(shell::extension(deps))?;
  #[cfg(feature = "desktop")]
  install(crate::execution::computer::extension(deps))?;
  install(tool_surface::extension(deps))?;
  install(codemode::extension(deps))?;
  install(closing_extension)?;
  crate::execution::ran_effects::install(deps);
  crate::execution::ran_effects::register_host_requests(deps);
  registry.fix_roster();
  Ok(registry)
}
