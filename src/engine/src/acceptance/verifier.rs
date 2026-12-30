use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Weak};

use eukhe_bend::rules::attack;
use eukhe_bend::rules::strength::{self, Step as StrengthStep, Strength};
use eukhe_bend::rules::verify::{self, Action, Actor, AnswerFacts, Op, Verdict};
use eukhe_chord::context::Context;
use eukhe_durable::harness::define::hook;
use eukhe_durable::harness::types::{
  GenerationHooks, HookApi, HookRegistration, YieldContinuation,
};
use eukhe_durable::harness::{Conversation, GENERATION_TASK};
use eukhe_durable::session::{SessionError, SessionResult};
use eukhe_durable::types::{ConversationId, EntryDraft, TaskId};
use eukhe_types::acceptance::{
  counterexample_at, AcceptanceCheck, AcceptanceEnd, AcceptanceLabel, AttackOutcome, CheckResult,
  CheckSpec, CheckVerdict, StrengthBar, StrengthMark,
};
use eukhe_types::input_origin::InputOrigin;
use eukhe_types::pi_ai::UserContent;
use futures::FutureExt;
use serde_json::json;

use super::docs::{mark_of, strength_of, AcceptanceDoc, YieldRecord, ACCEPTANCE_DOC};
use super::evidence::{Gatherer, Round, DEFAULT_CHECK_TIMEOUT_MS, MAX_USER_MESSAGE_CHARS};
use super::ops::{core_error, doc_parts, doc_state, label_of};
use super::strength::{AttackProbe, Attacker, Breaker, Gauged, Pass, Probe, MAX_ATTACKS};
use super::workspace::user_messages;
use super::ACCEPTANCE_CUSTOM_TYPE;
use crate::orchestration::autonomous::config::now_millis;
use crate::orchestration::autonomous::{
  conversation_of, open_doc, read_doc, user_input_queued, write_doc,
};
use crate::orchestration::children::has_unsettled_children;
use crate::orchestration::workflow::unsettled_runs;
use crate::session::pending::{pending_work, PendingWorkError};
use crate::session::{HarnessCell, HostDeps};
use crate::storage::entries::custom_entry_draft;

#[derive(Clone)]
pub(crate) struct Verifier {
  pub(crate) harness: HarnessCell,
  pub(crate) gatherer: Gatherer,
  pub(crate) breaker: Arc<dyn Breaker>,
  pub(crate) attacker: Arc<dyn Attacker>,
  pub(crate) deps: Option<Weak<HostDeps>>,
}

pub(crate) fn generation_hooks(verifier: &Verifier) -> HookRegistration {
  let yielded = verifier.clone();
  let effects = verifier.clone();
  let preparing = verifier.clone();
  hook(
    &*GENERATION_TASK,
    GenerationHooks {
      before_prepare: Some(Arc::new(move |api, cx| {
        let (verifier, api, cx) = (preparing.clone(), api.clone(), cx.clone());
        async move {
          verifier.retire_defaults(&api, &cx).await?;
          Ok(None)
        }
        .boxed()
      })),
      on_yield: Some(Arc::new(move |_, api, cx| {
        let verifier = yielded.clone();
        let api = api.clone();
        let cx = cx.clone();
        async move {
          Ok(
            verifier
              .on_yield(&api, &cx)
              .await?
              .map(|text| YieldContinuation {
                r#continue: UserContent::Text(text),
                origin: InputOrigin::Director,
              }),
          )
        }
        .boxed()
      })),
      after_tools: Some(Arc::new(move |_, _, api, cx| {
        let verifier = effects.clone();
        let api = api.clone();
        let cx = cx.clone();
        async move { verifier.after_tools(&api, &cx).await }.boxed()
      })),
      ..GenerationHooks::default()
    },
  )
}

enum Step {
  Decided(Option<String>),
  Run {
    revision: u64,
    index: usize,
    round: Round,
  },
  Measure {
    revision: u64,
    index: usize,
    probe: Box<Probe>,
  },
  Attack {
    revision: u64,
    probe: Box<AttackProbe>,
  },
}

fn recorded_for(doc: &AcceptanceDoc, task_id: TaskId) -> Option<&YieldRecord> {
  doc
    .yield_record
    .as_ref()
    .filter(|record| record.task_id == task_id)
}

impl Verifier {
  #[tracing::instrument(skip_all)]
  async fn on_yield(&self, api: &HookApi, cx: &Context) -> SessionResult<Option<String>> {
    let conversation_id = api.conversation_id();
    let task_id = api.task_id();
    let Some(mut doc) = read_doc(api, &ACCEPTANCE_DOC, conversation_id, cx).await? else {
      return Ok(None);
    };
    let conversation = conversation_of(&self.harness.require()?, conversation_id, cx).await?;
    let held = self.held(api, cx).await?;
    if doc.automatic.is_some() {
      if held {
        return Ok(None);
      }
      doc = self.choose_defaults(&conversation, doc, cx).await?;
      if doc.checks.is_empty() {
        return Ok(None);
      }
    }
    let now = doc_state(&conversation, &doc, cx).await?;
    doc.recover(now);
    if let Some(record) = recorded_for(&doc, task_id) {
      return Ok(record.r#continue.clone());
    }
    let facts = AnswerFacts {
      held,
      checked: !doc.checks.is_empty(),
      claimed: doc.claimed,
      ended: doc.last_end.as_ref().is_some_and(|end| end.at == now),
    };
    if !verify::claims(facts).map_err(core_error)? {
      return Ok(None);
    }
    self.settle(&conversation, task_id, cx).await
  }

  async fn held(&self, api: &HookApi, cx: &Context) -> SessionResult<bool> {
    let conversation_id = api.conversation_id();
    if user_input_queued(api, conversation_id, cx).await?
      || has_unsettled_children(api, conversation_id, cx).await?
      || unsettled_runs(api, conversation_id, cx).await?.count > 0
    {
      return Ok(true);
    }
    let Some(deps) = self.deps.as_ref().and_then(Weak::upgrade) else {
      return Ok(false);
    };
    let harness = deps.harness.require()?;
    pending_work(&deps, &harness, conversation_id, cx)
      .await
      .map(|work| !work.is_none())
      .map_err(|PendingWorkError::Read(error)| error)
  }

  async fn settle(
    &self,
    conversation: &Conversation,
    task_id: TaskId,
    cx: &Context,
  ) -> SessionResult<Option<String>> {
    let conversation_id = conversation.id();
    let harness = self.harness.require()?;
    let mut runs = 0_usize;
    let mut movers = BTreeSet::new();
    loop {
      let current = read_doc(&harness, &ACCEPTANCE_DOC, conversation_id, cx)
        .await?
        .unwrap_or_default();
      let before = doc_parts(conversation, &current, cx).await?;
      let now = before.state();
      let unsettled = (runs >= current.checks.len().saturating_mul(2).saturating_add(4))
        .then(|| unsettled_reason(&movers));
      let cwd = self.gatherer.cwd.clone();
      let step = conversation
                .commit(
                    move |tx| async move {
                        let (draft, mut doc) = open_doc(&tx, &ACCEPTANCE_DOC, conversation_id).await?;
                        doc.recover(now);
                        if let Some(record) = recorded_for(&doc, task_id) {
                            return Ok(Step::Decided(record.r#continue.clone()));
                        }
                        let (mut doc, action, next) = advance(doc, now, unsettled.as_deref())?;
                        let step = match action {
                            Action::Run { index } => {
                                let index = usize::try_from(index).unwrap_or(usize::MAX);
                                if index >= doc.checks.len() {
                                    return Err(SessionError::error(
                                        format!("the compiled core asked for acceptance check {index}, which the session does not hold"),
                                    ));
                                }
                                write_doc(&draft, &doc)?;
                                return Ok(Step::Run {
                                    revision: doc.revision,
                                    index,
                                    round: Round {
                                        checks: doc.checks,
                                        at: now,
                                        baseline: doc.baseline,
                                        before: doc.automatic.map(|auto| auto.before),
                                    },
                                });
                            }
                            Action::Rest => {
                                doc.adopt(&next, None)?;
                                Step::Decided(None)
                            }
                            Action::Return => {
                                doc.tries = next.tries;
                                let text = return_text(&doc, now);
                                doc.yield_record = Some(YieldRecord {
                                    task_id,
                                    r#continue: Some(text.clone()),
                                });
                                let message = format!(
                                    "Acceptance not verified: {}. Returned to the worker ({} of {}).",
                                    outcome_line(&doc, now), doc.tries, doc.max_returns
                                );
                                let row = verdict_row(&doc, now, "returned", message)?;
                                doc.adopt(&next, None)?;
                                doc.last_end = None;
                                tx.append_entry(conversation_id, row).await?;
                                Step::Decided(Some(text))
                            }
                            Action::End(ended) => {
                                let gauges = doc.gauges();
                                let label = match strength::settle(ended, now, &gauges)
                                    .map_err(core_error)?
                                {
                                    StrengthStep::Measure { index } => {
                                        let index = usize::try_from(index).unwrap_or(usize::MAX);
                                        let Some(probe) = doc
                                            .checks
                                            .get(index)
                                            .and_then(|check| probe_of(check, &doc, &cwd, now)) else { return Err(::core::convert::Into::into(SessionError::error(format!(
                                            "the compiled core asked to measure acceptance check {index}, which the session does not hold as a gauged check"
                                        )))); };
                                        write_doc(&draft, &doc)?;
                                        return Ok(Step::Measure {
                                            revision: doc.revision,
                                            index,
                                            probe: Box::new(probe),
                                        });
                                    }
                                    StrengthStep::End(label) => label,
                                };
                                let outcomes = doc.outcomes(now);
                                let passing = all_checks_passed(label_of(label));
                                let strengths: Vec<Strength> = if passing {
                                    gauges
                                        .iter()
                                        .map(|&gauge| {
                                            strength::strength(now, gauge)
                                                .map_err(SessionError::other)
                                        })
                                        .collect::<SessionResult<_>>()?
                                } else {
                                    Vec::new()
                                };
                                if passing && outcomes.len() < MAX_ATTACKS && clear(&strengths)
                                    && (doc.automatic.is_none() || doc.checks.iter().any(|check| matches!(check.spec, CheckSpec::Command { .. }))) {
                                    let probe = attack_probe_of(
                                        &doc,
                                        &cwd,
                                        now,
                                        conversation_id,
                                        outcomes.len() + 1,
                                    );
                                    write_doc(&draft, &doc)?;
                                    return Ok(Step::Attack {
                                        revision: doc.revision,
                                        probe: Box::new(probe),
                                    });
                                }
                                let label = label_of(
                                    attack::label(ended, now, &gauges, &outcomes)
                                        .map_err(core_error)?,
                                );
                                let returns = doc.tries;
                                doc.adopt(&next, None)?;
                                doc.last_end = Some(AcceptanceEnd {
                                    label,
                                    at: now,
                                    ended_at: now_millis(),
                                    returns,
                                });
                                doc.yield_record = Some(YieldRecord {
                                    task_id,
                                    r#continue: None,
                                });
                                let message = format!(
                                    "Acceptance {}: {}.",
                                    label.text(),
                                    end_line(&doc, now, label, &strengths)
                                );
                                let row = verdict_row(&doc, now, label.as_str(), message)?;
                                tx.append_entry(conversation_id, row).await?;
                                Step::Decided(None)
                            }
                        };
                        write_doc(&draft, &doc)?;
                        Ok(step)
                    },
                    cx,
                )
                .await?;
      let (revision, index, round) = match step {
        Step::Decided(continuation) => return Ok(continuation),
        Step::Measure {
          revision,
          index,
          probe,
        } => {
          runs += 1;
          self
            .measure(conversation, revision, index, *probe, cx)
            .await?;
          continue;
        }
        Step::Attack { revision, probe } => {
          runs += 1;
          self.attack(conversation, revision, *probe, cx).await?;
          continue;
        }
        Step::Run {
          revision,
          index,
          round,
        } => (revision, index, round),
      };
      runs += 1;
      let (verdict, mut result) = self
        .gatherer
        .check(conversation, &round.checks[index], &round, cx)
        .await?;
      let after = doc_parts(conversation, &current, cx).await?;
      let after_state = after.state();
      if after_state != now {
        movers.insert(index);
      }
      let at = if after.moved_in_workspace_only(&before) {
        after_state
      } else {
        now
      };
      result.at = at;
      conversation
        .commit(
          move |tx| async move {
            let (draft, mut doc) = open_doc(&tx, &ACCEPTANCE_DOC, conversation_id).await?;
            let record = Op::Record {
              revision,
              index: u64::try_from(index).unwrap_or(u64::MAX),
              verdict,
              at,
            };
            let (admitted, next) =
              verify::act(Actor::Verifier, record, &doc.core()).map_err(core_error)?;
            if admitted {
              doc.adopt(&next, Some((index, result)))?;
              write_doc(&draft, &doc)?;
            }
            Ok(())
          },
          cx,
        )
        .await?;
    }
  }

  async fn attack(
    &self,
    conversation: &Conversation,
    revision: u64,
    mut probe: AttackProbe,
    cx: &Context,
  ) -> SessionResult<()> {
    probe.messages = user_messages(conversation, MAX_USER_MESSAGE_CHARS, cx).await?;
    let mark = self.attacker.attack(probe, cx).await?;
    let conversation_id = conversation.id();
    record_on_revision(conversation, conversation_id, revision, cx, move |doc| {
      doc.add_attack(mark);
      Ok(())
    })
    .await
  }

  async fn measure(
    &self,
    conversation: &Conversation,
    revision: u64,
    index: usize,
    probe: Probe,
    cx: &Context,
  ) -> SessionResult<()> {
    let at = probe.at;
    let found = self.breaker.measure(probe, cx).await?;
    let mark = StrengthMark {
      caught: found.caught,
      ran: found.ran,
      planned: found.planned,
      at,
      survivors: found.survivors,
      note: found.note,
      measured_at: now_millis(),
    };
    let conversation_id = conversation.id();
    record_on_revision(conversation, conversation_id, revision, cx, move |doc| {
      let (admitted, next) = strength::record(
        Actor::Verifier,
        u64::try_from(index).unwrap_or(u64::MAX),
        mark_of(&mark),
        &doc.gauges(),
      )
      .map_err(core_error)?;
      if admitted {
        doc.adopt_mark(&next, index, mark)?;
      }
      Ok(())
    })
    .await
  }

  async fn after_tools(&self, api: &HookApi, cx: &Context) -> SessionResult<()> {
    let conversation_id = api.conversation_id();
    let ended = read_doc(api, &ACCEPTANCE_DOC, conversation_id, cx)
      .await?
      .is_some_and(|doc| doc.last_end.is_some());
    if !ended {
      return Ok(());
    }
    conversation_of(&self.harness.require()?, conversation_id, cx)
      .await?
      .commit(
        move |tx| async move {
          let (draft, mut doc) = open_doc(&tx, &ACCEPTANCE_DOC, conversation_id).await?;
          doc.last_end = None;
          write_doc(&draft, &doc)
        },
        cx,
      )
      .await
  }
}

async fn record_on_revision(
  conversation: &Conversation,
  conversation_id: ConversationId,
  of: u64,
  cx: &Context,
  record: impl FnOnce(&mut AcceptanceDoc) -> SessionResult<()> + Send + 'static,
) -> SessionResult<()> {
  conversation
    .commit(
      move |tx| async move {
        let (draft, mut doc) = open_doc(&tx, &ACCEPTANCE_DOC, conversation_id).await?;
        if doc.revision != of {
          return Ok(());
        }
        record(&mut doc)?;
        write_doc(&draft, &doc)
      },
      cx,
    )
    .await
}

fn advance(
  mut doc: AcceptanceDoc,
  now: u64,
  unsettled: Option<&str>,
) -> SessionResult<(AcceptanceDoc, Action, verify::Acceptance)> {
  if !doc.claimed {
    let (_, claimed) = verify::act(Actor::Worker, Op::Claim, &doc.core()).map_err(core_error)?;
    doc.adopt(&claimed, None)?;
  }
  loop {
    let claim = doc.claim(now);
    let (action, mut next) = verify::advance(now, doc.max_returns, &claim).map_err(core_error)?;
    let checks = doc.checks.len();
    if next.slots.get(checks..) != claim.slots.get(checks..) {
      return Err(SessionError::error(
        "the compiled core changed the claim's counterexample",
      ));
    }
    next.slots.truncate(checks);
    let (Action::Run { index }, Some(reason)) = (&action, unsettled) else {
      return Ok((doc, action, next));
    };
    let slot = usize::try_from(*index).unwrap_or(usize::MAX);
    let record = Op::Record {
      revision: doc.revision,
      index: *index,
      verdict: Verdict::Unjudged,
      at: now,
    };
    let (admitted, recorded) =
      verify::act(Actor::Verifier, record, &doc.core()).map_err(core_error)?;
    if !admitted {
      return Err(SessionError::error(format!(
        "the compiled core refused to record acceptance check {slot} unjudged"
      )));
    }
    let result = CheckResult {
      verdict: CheckVerdict::Unjudged,
      at: now,
      summary: reason.to_owned(),
      evidence: String::new(),
      judged_at: now_millis(),
    };
    doc.adopt(&recorded, Some((slot, result)))?;
  }
}

fn count_checks(count: usize) -> String {
  if count == 1 {
    "1 acceptance check".to_owned()
  } else {
    format!("{count} acceptance checks")
  }
}

pub(crate) fn describe(spec: &CheckSpec) -> String {
  if let CheckSpec::Command {
    command, expect, ..
  } = spec
  {
    format!("command `{command}` (expect exit {expect})")
  } else if let CheckSpec::Judge { condition, .. } = spec {
    format!("judge: {condition}")
  } else if let CheckSpec::Until { command, .. } = spec {
    format!("until `{command}`")
  } else {
    "intent: what the user's messages ask for now holds on the final state".to_owned()
  }
}

fn gauged(check: &AcceptanceCheck) -> Option<Gauged> {
  let (command, pass, timeout_ms) = if let CheckSpec::Command {
    command,
    expect,
    timeout_ms,
    ..
  } = &check.spec
  {
    (command, Pass::Exit(*expect), *timeout_ms)
  } else if let CheckSpec::Until {
    command,
    timeout_ms,
    ..
  } = &check.spec
  {
    (command, Pass::Holds, *timeout_ms)
  } else {
    return None;
  };
  Some(Gauged {
    command: command.clone(),
    pass,
    timeout_ms: timeout_ms.unwrap_or(DEFAULT_CHECK_TIMEOUT_MS),
  })
}

struct ProbeContext {
  protected: Vec<String>,
  workspace: PathBuf,
  baseline: Option<String>,
}

fn probe_context(doc: &AcceptanceDoc, cwd: &Path) -> ProbeContext {
  ProbeContext {
    protected: doc
      .checks
      .iter()
      .flat_map(|check| &check.protected)
      .map(|file| file.path.clone())
      .collect(),
    workspace: doc.workspace.clone().unwrap_or_else(|| cwd.to_path_buf()),
    baseline: doc.baseline.clone(),
  }
}

fn probe_of(check: &AcceptanceCheck, doc: &AcceptanceDoc, cwd: &Path, at: u64) -> Option<Probe> {
  let check = gauged(check)?;
  let context = probe_context(doc, cwd);
  Some(Probe {
    command: check.command,
    pass: check.pass,
    timeout_ms: check.timeout_ms,
    protected: context.protected,
    workspace: context.workspace,
    baseline: context.baseline,
    at,
  })
}

fn clear(strengths: &[Strength]) -> bool {
  !strengths
    .iter()
    .any(|strength| matches!(*strength, Strength::Weak | Strength::Unshown))
}

fn attack_probe_of(
  doc: &AcceptanceDoc,
  cwd: &Path,
  at: u64,
  conversation_id: eukhe_durable::types::ConversationId,
  number: usize,
) -> AttackProbe {
  let checks: Vec<String> = doc
    .checks
    .iter()
    .enumerate()
    .map(|(index, check)| {
      let protected: Vec<&str> = check
        .protected
        .iter()
        .map(|file| file.path.as_str())
        .collect();
      if protected.is_empty() {
        format!("{}. {}", index + 1, describe(&check.spec))
      } else {
        format!(
          "{}. {} (its files: {})",
          index + 1,
          describe(&check.spec),
          protected.join(", ")
        )
      }
    })
    .collect();
  let gauged: Vec<Gauged> = doc.checks.iter().filter_map(gauged).collect();
  let context = probe_context(doc, cwd);
  AttackProbe {
    conversation_id,
    messages: Vec::new(),
    checks,
    gauged,
    protected: context.protected,
    workspace: context.workspace,
    baseline: context.baseline,
    at,
    number,
  }
}

fn outcome_line(doc: &AcceptanceDoc, now: u64) -> String {
  if let Some(attack) = counterexample_at(&doc.attacks, now) {
    return format!("the code under test fails a blind attack: {}", attack.note);
  }
  let open: Vec<String> = doc
    .checks
    .iter()
    .enumerate()
    .filter_map(|(index, check)| {
      let standing = standing_of(check);
      if let Standing::Judged(result) = standing {
        Some(format!(
          "check {} {} ({})",
          index + 1,
          result.verdict.as_str(),
          result.summary
        ))
      } else if let Standing::Confirmed = standing {
        None
      } else {
        Some(format!("check {} not judged", index + 1))
      }
    })
    .collect();
  if open.is_empty() {
    format!("{} confirmed", count_checks(doc.checks.len()))
  } else {
    open.join("; ")
  }
}

/// A check's verdict as the lines of a verdict read it: the confirmed
/// hold their place, every other one names how it ended.
#[derive(Clone, Copy)]
enum Standing<'a> {
  Confirmed,
  Judged(&'a CheckResult),
  NotJudged,
}

fn standing_of(check: &AcceptanceCheck) -> Standing<'_> {
  check.result.as_ref().map_or(Standing::NotJudged, |result| {
    if result.verdict == CheckVerdict::Confirmed {
      Standing::Confirmed
    } else {
      Standing::Judged(result)
    }
  })
}

pub(crate) fn strength_text_of(
  check: &AcceptanceCheck,
  now: u64,
  strength: Strength,
) -> Option<String> {
  let pct = match check.spec.bar() {
    StrengthBar::Exempt => return None,
    StrengthBar::Waived => return Some("strength waived by the task's owner".to_owned()),
    StrengthBar::Needs(pct) => pct,
  };
  let mark = check.strength.as_ref().filter(|mark| mark.at == now);
  Some(match (strength, mark) {
    (Strength::Strong, Some(mark)) => format!(
      "caught {} of {} breaks (needs {pct} %)",
      mark.caught, mark.ran
    ),
    (Strength::Weak, Some(mark)) if mark.ran == 0 => format!(
      "weak, {}",
      mark.note.as_deref().unwrap_or("nothing to break")
    ),
    (Strength::Weak, Some(mark)) => {
      let caught = format!(
        "weak, caught {} of {} breaks (needs {pct} %)",
        mark.caught, mark.ran
      );
      if mark.survivors.is_empty() {
        caught
      } else {
        let survived: Vec<String> = mark
          .survivors
          .iter()
          .map(|survivor| format!("{}:{} {}", survivor.path, survivor.line, survivor.change))
          .collect();
        format!("{caught}; survived: {}", survived.join("; "))
      }
    }
    (Strength::Unshown, Some(mark)) => format!(
      "not shown to catch broken code, {} ({} of {} breaks ran)",
      mark
        .note
        .as_deref()
        .unwrap_or("the measurement was cut short"),
      mark.ran,
      mark.planned
    ),
    (Strength::Strong | Strength::Weak | Strength::Unshown | Strength::Free, _) => {
      format!("not measured on this state (needs {pct} % of the breaks caught)")
    }
  })
}

/// # Errors
pub(crate) fn strength_text(check: &AcceptanceCheck, now: u64) -> SessionResult<Option<String>> {
  Ok(strength_text_of(check, now, strength_of(check, now)?))
}

fn strength_line(doc: &AcceptanceDoc, now: u64, outcome: &str, strengths: &[Strength]) -> String {
  let (mut caught, mut ran, mut shown) = (0_u64, 0_u64, false);
  let mut blocks = Vec::new();
  for (index, (check, strength)) in doc.checks.iter().zip(strengths).enumerate() {
    if let Strength::Strong = *strength {
      shown = true;
      if let Some(mark) = &check.strength {
        caught += mark.caught;
        ran += mark.ran;
      }
    } else if matches!(*strength, Strength::Weak | Strength::Unshown) {
      if let Some(text) = strength_text_of(check, now, *strength) {
        blocks.push(format!("check {}: {text}", index + 1));
      }
    }
  }
  let mut clean = 0;
  for (index, attack) in doc
    .attacks
    .iter()
    .filter(|attack| attack.at == now)
    .enumerate()
  {
    if let AttackOutcome::Survived = attack.outcome {
      blocks.push(format!(
        "blind attack {} survived: {}",
        index + 1,
        attack.note
      ));
    } else if let AttackOutcome::Clean = attack.outcome {
      clean += 1;
    }
  }
  if !blocks.is_empty() {
    return format!("{outcome}; {}", blocks.join("; "));
  }
  if shown {
    let cleaned = match clean {
      0 => String::new(),
      1 => ", 1 blind attack ran clean".to_owned(),
      n => format!(", {n} blind attacks ran clean"),
    };
    return format!("{outcome}, caught {caught} of {ran} breaks{cleaned}");
  }
  if clean >= MAX_ATTACKS {
    return format!("{outcome}, {clean} blind attacks ran clean");
  }
  let reason = judges_only(&doc.checks).unwrap_or("no check was shown to catch broken code");
  let progress = if clean > 0 {
    format!("; {clean} did")
  } else {
    String::default()
  };
  format!(
        "{outcome}; {reason} (a judge or a waived check certifies nothing without {MAX_ATTACKS} blind attacks that ran clean{progress})"
    )
}

pub(crate) fn judges_only(checks: &[AcceptanceCheck]) -> Option<&'static str> {
  if checks.is_empty()
    || checks
      .iter()
      .any(|check| check.spec.bar() != StrengthBar::Exempt)
  {
    None
  } else if checks
    .iter()
    .all(|check| matches!(check.spec, CheckSpec::Intent { .. }))
  {
    Some("only the intent check ran")
  } else {
    Some("only judges ran")
  }
}

fn all_checks_passed(label: AcceptanceLabel) -> bool {
  !matches!(label, AcceptanceLabel::Failed | AcceptanceLabel::Unverified)
}

fn end_line(
  doc: &AcceptanceDoc,
  now: u64,
  label: AcceptanceLabel,
  strengths: &[Strength],
) -> String {
  let outcome = outcome_line(doc, now);
  if all_checks_passed(label) {
    strength_line(doc, now, &outcome, strengths)
  } else {
    outcome
  }
}

fn unsettled_reason(movers: &BTreeSet<usize>) -> String {
  let named: Vec<String> = movers.iter().map(|index| (index + 1).to_string()).collect();
  if named.is_empty() {
    "the state kept changing while the checks ran".to_owned()
  } else if let [one] = named.as_slice() {
    format!("the state kept changing while the checks ran: the runs of check {one} changed it")
  } else {
    format!(
      "the state kept changing while the checks ran: the runs of checks {} changed it",
      named.join(", ")
    )
  }
}

fn return_text(doc: &AcceptanceDoc, now: u64) -> String {
  let counterexample = counterexample_at(&doc.attacks, now);
  let reason = if counterexample.is_some() {
    "the code under test failed a blind attack"
  } else {
    "an acceptance check failed or could not judge the current state"
  };
  let mut lines = vec![format!(
        "[acceptance: not verified] The harness checked your claim that the task is done: {reason} (return {} of {}).",
        doc.tries, doc.max_returns
    )];
  if let Some(attack) = counterexample {
    lines.push(format!("<evidence>\n{}\n</evidence>", attack.note));
  }
  let mut intent_unmet = false;
  for (index, check) in doc.checks.iter().enumerate() {
    let head = format!("{}. {}", index + 1, describe(&check.spec));
    let standing = standing_of(check);
    if let Standing::Confirmed = standing {
      lines.push(format!("{head}: confirmed"));
      continue;
    }
    if let Standing::Judged(result) = standing {
      lines.push(format!(
        "{head}: {}: {}",
        result.verdict.as_str(),
        result.summary
      ));
      if !result.evidence.is_empty() {
        lines.push(format!("<evidence>\n{}\n</evidence>", result.evidence));
      }
    } else {
      lines.push(format!("{head}: not judged"));
    }
    intent_unmet |= matches!(check.spec, CheckSpec::Intent { .. });
  }
  if intent_unmet {
    lines.push(
            "Only the `bash` tool's runs, as the harness recorded them, count as commands you ran: a python cell's `bash()` is never evidence. If the task needs a command run (the tests, a build) and you ran it in a python cell, run it again with the `bash` tool."
                .to_owned(),
        );
  }
  lines.push(if counterexample.is_some() {
    "Fix the code so the witness produces the required output, then finish again. Every check runs again on the final state; only the task's owner sets checks."
      .to_owned()
  } else {
    "Fix the work so that every check passes (a check that could not judge, e.g. a timeout, runs again too), then finish again. Every check runs again on the final state; only the task's owner sets checks."
      .to_owned()
  });
  lines.join("\n\n")
}

fn verdict_row(
  doc: &AcceptanceDoc,
  now: u64,
  outcome: &str,
  text: String,
) -> SessionResult<EntryDraft> {
  Ok(custom_entry_draft(
    ACCEPTANCE_CUSTOM_TYPE,
    UserContent::Text(text),
    true,
    Some(json!({
        "outcome": outcome,
        "state": now,
        "revision": doc.revision,
        "tries": doc.tries,
        "maxReturns": doc.max_returns,
        "checks": doc.checks,
        "attacks": doc.attacks.iter().filter(|mark| mark.at == now).collect::<Vec<_>>(),
    })),
    now_millis(),
  )?)
}
