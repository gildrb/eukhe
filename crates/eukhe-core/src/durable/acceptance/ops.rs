use std::path::{Path, PathBuf};

use eukhe_bend::rules::verify::{self, Actor, Label, Op};
use eukhe_bend::rules::{attack, autonomous, strength};
use eukhe_chord::context::Context;
use eukhe_durable::harness::{Conversation, Harness};
use eukhe_durable::session::{SessionError, SessionResult};
use eukhe_durable::types::{ConversationId, DocumentReader};
use eukhe_types::acceptance::{
  owner_checks, AcceptanceCheck, AcceptanceLabel, AcceptanceSeed, AcceptanceState, CheckSpec,
};

use super::docs::{AcceptanceDoc, ACCEPTANCE_DOC};
use super::evidence::protect;
use super::workspace::{state_parts, StateParts};
use crate::durable::autonomous::{conversation_of, open_doc, read_doc, write_doc};

pub(crate) fn core_error(error: eukhe_bend::Error) -> SessionError {
  SessionError::other(error)
}

pub(crate) fn label_of(label: strength::Label) -> AcceptanceLabel {
  match label {
    strength::Label::Verified => AcceptanceLabel::Verified,
    strength::Label::Failed => AcceptanceLabel::Failed,
    strength::Label::Unverified => AcceptanceLabel::Unverified,
    strength::Label::Passed => AcceptanceLabel::ChecksPassedUnconfined,
    strength::Label::Uncertified => AcceptanceLabel::ChecksPassedNotCertified,
  }
}

/// # Errors
pub(crate) async fn doc_state(
  conversation: &Conversation,
  doc: &AcceptanceDoc,
  cx: &Context,
) -> SessionResult<u64> {
  Ok(doc_parts(conversation, doc, cx).await?.state())
}

/// # Errors
pub(crate) async fn doc_parts(
  conversation: &Conversation,
  doc: &AcceptanceDoc,
  cx: &Context,
) -> SessionResult<StateParts> {
  state_parts(conversation, doc.workspace.as_deref(), cx).await
}

pub(crate) fn served(doc: &AcceptanceDoc, now: u64) -> SessionResult<AcceptanceState> {
  let checked = verify::label(now, &doc.slots()).map_err(core_error)?;
  let label = attack::label(checked, now, &doc.gauges(), &doc.outcomes(now)).map_err(core_error)?;
  Ok(AcceptanceState {
    label: label_of(label),
    state: now,
    revision: doc.revision,
    checks: doc.checks.clone(),
    claimed: doc.claimed,
    tries: doc.tries,
    max_returns: doc.max_returns,
    last_end: doc.last_end.clone(),
    attacks: doc.attacks.clone(),
  })
}

/// # Errors
pub async fn acceptance_state(
  harness: &Harness,
  conversation_id: ConversationId,
  cx: &Context,
) -> SessionResult<AcceptanceState> {
  let doc = read_doc(harness, &ACCEPTANCE_DOC, conversation_id, cx)
    .await?
    .unwrap_or_default();
  let conversation = conversation_of(harness, conversation_id, cx).await?;
  served(&doc, doc_state(&conversation, &doc, cx).await?)
}

pub(crate) async fn stored(
  reader: &(impl DocumentReader + ?Sized),
  conversation_id: ConversationId,
  cx: &Context,
) -> SessionResult<Option<AcceptanceDoc>> {
  read_doc(reader, &ACCEPTANCE_DOC, conversation_id, cx).await
}

/// # Errors
pub(crate) async fn protected_files(
  reader: &(impl DocumentReader + ?Sized),
  conversation_id: ConversationId,
  cwd: &Path,
  cx: &Context,
) -> SessionResult<Vec<PathBuf>> {
  let Some(doc) = stored(reader, conversation_id, cx).await? else {
    return Ok(Vec::new());
  };
  let workspace = doc.workspace.as_deref().unwrap_or(cwd);
  Ok(
    doc
      .checks
      .iter()
      .flat_map(|check| &check.protected)
      .map(|file| workspace.join(&file.path))
      .collect(),
  )
}

/// # Errors
pub async fn acceptance_exit_code(
  harness: &Harness,
  conversation_id: ConversationId,
  base: u64,
  cx: &Context,
) -> SessionResult<u64> {
  let doc = stored(harness, conversation_id, cx)
    .await?
    .unwrap_or_default();
  let conversation = conversation_of(harness, conversation_id, cx).await?;
  let now = doc_state(&conversation, &doc, cx).await?;
  attack::exit(base, now, &doc.slots(), &doc.gauges(), &doc.outcomes(now)).map_err(core_error)
}

pub(crate) struct MissingRequirement {
  pub(crate) missing: &'static str,
  pub(crate) refusal: &'static str,
}

pub(crate) fn missing_requirement(spec: &CheckSpec) -> Option<MissingRequirement> {
  let blank = |text: &str| text.trim().is_empty();
  match spec {
    CheckSpec::Command { command, .. } | CheckSpec::Until { command, .. } => blank(command)
      .then_some(MissingRequirement {
        missing: "a command",
        refusal: "an acceptance check needs a command",
      }),
    CheckSpec::Judge { condition, .. } => blank(condition).then_some(MissingRequirement {
      missing: "a condition",
      refusal: "a judge check needs a condition",
    }),
    CheckSpec::Intent { .. } => None,
  }
}

/// # Errors
pub(crate) async fn assign(
  harness: &Harness,
  conversation_id: ConversationId,
  who: Actor,
  specs: Vec<CheckSpec>,
  max_returns: Option<u64>,
  cwd: &Path,
  cx: &Context,
) -> SessionResult<AcceptanceState> {
  if let Some(missing) = specs.iter().find_map(missing_requirement) {
    return Err(SessionError::error(missing.refusal));
  }
  let checks: Vec<AcceptanceCheck> = specs
    .into_iter()
    .map(|spec| {
      let protected = match &spec {
        CheckSpec::Command { protect: paths, .. } => protect(cwd, paths),
        CheckSpec::Judge { .. } | CheckSpec::Until { .. } | CheckSpec::Intent { .. } => Vec::new(),
      };
      AcceptanceCheck {
        spec,
        protected,
        result: None,
        strength: None,
      }
    })
    .collect();
  let conversation = conversation_of(harness, conversation_id, cx).await?;
  let workspace = cwd.to_path_buf();
  let baseline = super::strength::baseline(cwd).await;
  let doc = conversation
    .commit(
      move |tx| async move {
        let (draft, mut doc) = open_doc(&tx, &ACCEPTANCE_DOC, conversation_id).await?;
        let count = u64::try_from(checks.len()).unwrap_or(u64::MAX);
        let (admitted, next) =
          verify::act(who, Op::Assign { checks: count }, &doc.core()).map_err(core_error)?;
        if !admitted {
          return Err(SessionError::error(match who {
            Actor::Owner => "the acceptance checks were refused: a task carries at most 64 checks",
            Actor::Worker | Actor::Verifier => {
              "only the task's owner sets its acceptance checks: this change was refused"
            }
          }));
        }
        doc.checks = checks;
        doc.attacks.clear();
        doc.adopt(&next, None)?;
        doc.max_returns = max_returns.unwrap_or(doc.max_returns);
        doc.last_end = None;
        doc.yield_record = None;
        doc.workspace = Some(workspace);
        doc.baseline = baseline;
        write_doc(&draft, &doc)?;
        Ok(doc)
      },
      cx,
    )
    .await?;
  served(&doc, doc_state(&conversation, &doc, cx).await?)
}

/// # Errors
pub async fn set_acceptance(
  harness: &Harness,
  conversation_id: ConversationId,
  specs: Vec<CheckSpec>,
  max_returns: Option<u64>,
  cwd: &Path,
  cx: &Context,
) -> SessionResult<AcceptanceState> {
  assign(
    harness,
    conversation_id,
    Actor::Owner,
    specs,
    max_returns,
    cwd,
    cx,
  )
  .await
}

/// # Errors
pub async fn seed_acceptance(
  harness: &Harness,
  conversation_id: ConversationId,
  seed: &AcceptanceSeed,
  cwd: &Path,
  cx: &Context,
) -> SessionResult<bool> {
  let current = stored(harness, conversation_id, cx)
    .await?
    .unwrap_or_default();
  let specs = seed.specs();
  let same_checks = current
    .checks
    .iter()
    .map(|check| &check.spec)
    .eq(specs.iter());
  let same_cap = seed
    .max_returns
    .is_none_or(|max_returns| max_returns == current.max_returns);
  if same_checks && same_cap {
    return Ok(false);
  }
  set_acceptance(harness, conversation_id, specs, seed.max_returns, cwd, cx).await?;
  Ok(true)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AnswerChecks {
  Unchecked,
  Returned,
  Ended(AcceptanceLabel),
}

impl AnswerChecks {
  pub(crate) fn core(self) -> autonomous::Checks {
    match self {
      Self::Unchecked => autonomous::Checks::Unchecked,
      Self::Returned => autonomous::Checks::Returned,
      Self::Ended(label) => autonomous::Checks::Ended(match label {
        AcceptanceLabel::Verified => Label::Verified,
        AcceptanceLabel::Failed => Label::Failed,
        AcceptanceLabel::Unverified => Label::Unverified,
        AcceptanceLabel::ChecksPassedUnconfined | AcceptanceLabel::ChecksPassedNotCertified => {
          Label::Passed
        }
      }),
    }
  }
}

/// # Errors
pub(crate) async fn checks_at(
  reader: &(impl DocumentReader + ?Sized),
  conversation_id: ConversationId,
  task_id: eukhe_durable::types::TaskId,
  cx: &Context,
) -> SessionResult<AnswerChecks> {
  let Some(doc) = stored(reader, conversation_id, cx)
    .await?
    .filter(|doc| !doc.checks.is_empty())
  else {
    return Ok(AnswerChecks::Unchecked);
  };
  let returned = doc
    .yield_record
    .as_ref()
    .filter(|record| record.task_id == task_id)
    .is_some_and(|record| record.r#continue.is_some());
  Ok(match (returned, &doc.last_end) {
    (false, Some(end)) => AnswerChecks::Ended(end.label),
    (true, _) | (false, None) => AnswerChecks::Returned,
  })
}

/// # Errors
pub(crate) async fn autonomous_checks(
  harness: &Harness,
  conversation_id: ConversationId,
  added: Vec<CheckSpec>,
  max_returns: Option<u64>,
  cwd: &Path,
  cx: &Context,
) -> SessionResult<()> {
  let current: Vec<CheckSpec> = stored(harness, conversation_id, cx)
    .await?
    .unwrap_or_default()
    .checks
    .into_iter()
    .map(|check| check.spec)
    .collect();
  let fresh: Vec<CheckSpec> = added
    .into_iter()
    .filter(|spec| !current.contains(spec))
    .collect();
  let specs = match (current.is_empty(), fresh.is_empty()) {
    (true, _) => owner_checks(fresh, true),
    (false, true) if max_returns.is_none() => return Ok(()),
    (false, _) => current.into_iter().chain(fresh).collect(),
  };
  set_acceptance(harness, conversation_id, specs, max_returns, cwd, cx).await?;
  Ok(())
}
