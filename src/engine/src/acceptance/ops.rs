use std::path::{Path, PathBuf};

use eukhe_bend::rules::verify::{self, Actor, Label, Op};
use eukhe_bend::rules::{attack, autonomous, strength};
use eukhe_chord::context::Context;
use eukhe_durable::harness::{Conversation, Harness};
use eukhe_durable::session::{SessionError, SessionResult};
use eukhe_durable::types::{ConversationId, DocumentReader};
use eukhe_types::acceptance::{
  owner_checks, AcceptanceCheck, AcceptanceLabel, AcceptanceSeed, AcceptanceState, AttackOutcome,
  CheckSpec,
};

use super::docs::{AcceptanceDoc, ACCEPTANCE_DOC};
use super::evidence::protect;
use super::workspace::{state_parts, StateParts};
use crate::orchestration::autonomous::{conversation_of, open_doc, read_doc, write_doc};

pub(crate) fn core_error(error: eukhe_bend::Error) -> SessionError {
  SessionError::other(error)
}

/// The strength label and the acceptance label that carry the same
/// result, one pair per distinct outcome.
const LABELS: &[(AcceptanceLabel, strength::Label)] = &[
  (AcceptanceLabel::Verified, strength::Label::Verified),
  (AcceptanceLabel::Failed, strength::Label::Failed),
  (AcceptanceLabel::Unverified, strength::Label::Unverified),
  (
    AcceptanceLabel::ChecksPassedUnconfined,
    strength::Label::Passed,
  ),
  (
    AcceptanceLabel::ChecksPassedNotCertified,
    strength::Label::Uncertified,
  ),
];

/// The acceptance label as the compiled core's autonomous rule reads it.
const CORE_LABELS: &[(AcceptanceLabel, Label)] = &[
  (AcceptanceLabel::Verified, Label::Verified),
  (AcceptanceLabel::Failed, Label::Failed),
  (AcceptanceLabel::Unverified, Label::Unverified),
  (AcceptanceLabel::ChecksPassedUnconfined, Label::Passed),
  (AcceptanceLabel::ChecksPassedNotCertified, Label::Passed),
];

pub(crate) fn label_of(label: strength::Label) -> AcceptanceLabel {
  LABELS
    .iter()
    .find(|(_, strength_label)| *strength_label == label)
    .map_or(AcceptanceLabel::Unverified, |(acceptance, _)| *acceptance)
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

/// # Errors
pub(crate) async fn doc_parts_at(
  conversation: &Conversation,
  cwd: &Path,
  cx: &Context,
) -> SessionResult<StateParts> {
  state_parts(conversation, Some(cwd), cx).await
}

pub struct AcceptanceReport {
  pub acceptance: AcceptanceState,
  pub exit_code: u64,
}

struct Observation {
  acceptance: AcceptanceState,
  slots: Vec<verify::Slot>,
  gauges: Vec<strength::Gauge>,
  outcomes: Vec<attack::Outcome>,
}

fn replay_end(
  doc: &mut AcceptanceDoc,
  observed: Option<(u64, AcceptanceLabel)>,
) -> SessionResult<()> {
  let Some(end) = doc.settled_end().filter(|end| end.label.passed()) else {
    return Ok(());
  };
  let at = end.at;
  let label = if let Some((_, label)) = observed.filter(|(now, _)| *now == at) {
    label
  } else if doc
    .attacks
    .iter()
    .any(|mark| mark.at == at && mark.outcome == AttackOutcome::Clean)
  {
    let checked = verify::label(at, &doc.claim(at).slots).map_err(core_error)?;
    label_of(attack::label(checked, at, &doc.gauges(), &doc.outcomes(at)).map_err(core_error)?)
  } else {
    return Ok(());
  };
  if let Some(end) = &mut doc.last_end {
    end.label = label;
  }
  Ok(())
}

async fn observe(
  conversation: &Conversation,
  mut doc: AcceptanceDoc,
  cx: &Context,
) -> SessionResult<Observation> {
  let now = doc_state(conversation, &doc, cx).await?;
  doc.recover(now);
  let slots = doc.claim(now).slots;
  let gauges = doc.gauges();
  let outcomes = doc.outcomes(now);
  let checked = verify::label(now, &slots).map_err(core_error)?;
  let label = label_of(attack::label(checked, now, &gauges, &outcomes).map_err(core_error)?);
  replay_end(&mut doc, Some((now, label)))?;
  let acceptance = AcceptanceState {
    label,
    state: now,
    revision: doc.revision,
    checks: doc.checks,
    claimed: doc.claimed,
    tries: doc.tries,
    max_returns: doc.max_returns,
    last_end: doc.last_end,
    attacks: doc.attacks,
  };
  Ok(Observation {
    acceptance,
    slots,
    gauges,
    outcomes,
  })
}

async fn observation(
  harness: &Harness,
  conversation_id: ConversationId,
  cx: &Context,
) -> SessionResult<Observation> {
  let doc = stored(harness, conversation_id, cx)
    .await?
    .unwrap_or_default();
  let conversation = conversation_of(harness, conversation_id, cx).await?;
  observe(&conversation, doc, cx).await
}

/// # Errors
pub async fn acceptance_state(
  harness: &Harness,
  conversation_id: ConversationId,
  cx: &Context,
) -> SessionResult<AcceptanceState> {
  Ok(observation(harness, conversation_id, cx).await?.acceptance)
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
  let workspace = cwd;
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
pub(crate) async fn acceptance_report(
  harness: &Harness,
  conversation_id: ConversationId,
  base: u64,
  cx: &Context,
) -> SessionResult<AcceptanceReport> {
  let seen = observation(harness, conversation_id, cx).await?;
  let exit_code = attack::exit(
    base,
    seen.acceptance.state,
    &seen.slots,
    &seen.gauges,
    &seen.outcomes,
  )
  .map_err(core_error)?;
  Ok(AcceptanceReport {
    acceptance: seen.acceptance,
    exit_code,
  })
}

pub(crate) struct MissingRequirement {
  pub(crate) missing: &'static str,
  pub(crate) refusal: &'static str,
}

pub(crate) fn missing_requirement(spec: &CheckSpec) -> Option<MissingRequirement> {
  let blank = |text: &str| text.trim().is_empty();
  if let CheckSpec::Command { command, .. } | CheckSpec::Until { command, .. } = spec {
    blank(command).then_some(MissingRequirement {
      missing: "a command",
      refusal: "an acceptance check needs a command",
    })
  } else if let CheckSpec::Judge { condition, .. } = spec {
    blank(condition).then_some(MissingRequirement {
      missing: "a condition",
      refusal: "a judge check needs a condition",
    })
  } else {
    None
  }
}

pub(super) fn prepare(specs: Vec<CheckSpec>, cwd: &Path) -> SessionResult<Vec<AcceptanceCheck>> {
  if let Some(missing) = specs.iter().find_map(missing_requirement) {
    return Err(SessionError::error(missing.refusal));
  }
  specs
    .into_iter()
    .map(|spec| {
      let protected = match &spec {
        CheckSpec::Command { protect: paths, .. } => protect(cwd, paths)?,
        CheckSpec::Judge { .. } | CheckSpec::Until { .. } | CheckSpec::Intent { .. } => Vec::new(),
      };
      Ok(AcceptanceCheck {
        spec,
        protected,
        result: None,
        strength: None,
      })
    })
    .collect()
}

pub(super) fn replace(
  doc: &mut AcceptanceDoc,
  who: Actor,
  checks: Vec<AcceptanceCheck>,
) -> SessionResult<()> {
  let count = u64::try_from(checks.len()).unwrap_or(u64::MAX);
  let (admitted, next) =
    verify::act(who, Op::Assign { checks: count }, &doc.core()).map_err(core_error)?;
  if !admitted {
    let reason = if matches!(who, Actor::Owner) {
      "the acceptance checks were refused: a task carries at most 64 checks"
    } else {
      "only the task's owner sets its acceptance checks: this change was refused"
    };
    return Err(SessionError::error(reason));
  }
  doc.checks = checks;
  doc.attacks.clear();
  doc.adopt(&next, None)?;
  doc.last_end = None;
  doc.yield_record = None;
  Ok(())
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
  let checks = prepare(specs, cwd)?;
  let conversation = conversation_of(harness, conversation_id, cx).await?;
  let workspace = cwd.to_path_buf();
  let baseline = super::strength::baseline(cwd).await?;
  let doc = conversation
    .commit(
      move |tx| async move {
        let (draft, mut doc) = open_doc(&tx, &ACCEPTANCE_DOC, conversation_id).await?;
        replace(&mut doc, who, checks)?;
        doc.automatic = None;
        doc.max_returns = max_returns.unwrap_or(doc.max_returns);
        doc.workspace = Some(workspace);
        doc.baseline = baseline;
        write_doc(&draft, &doc)?;
        Ok(doc)
      },
      cx,
    )
    .await?;
  Ok(observe(&conversation, doc, cx).await?.acceptance)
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
  if same_checks && same_cap && current.automatic.is_none() && current.revision != 0 {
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
    if let Self::Ended(label) = self {
      autonomous::Checks::Ended(
        CORE_LABELS
          .iter()
          .find(|(acceptance, _)| *acceptance == label)
          .map_or(Label::Passed, |(_, core)| *core),
      )
    } else if let Self::Unchecked = self {
      autonomous::Checks::Unchecked
    } else {
      autonomous::Checks::Returned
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
  let Some(mut doc) = stored(reader, conversation_id, cx)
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
  replay_end(&mut doc, None)?;
  Ok(
    if let (false, Some(end)) = (returned || doc.claimed, doc.settled_end()) {
      AnswerChecks::Ended(end.label)
    } else {
      // A claim went back, or the answer was no claim the verifier
      // judged: the run adds nothing of its own.
      AnswerChecks::Returned
    },
  )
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
    .filter(|doc| doc.automatic.is_none())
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
