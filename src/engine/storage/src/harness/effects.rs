#[cfg(test)]
mod tests;

use std::sync::Arc;

use eukhe_bend::rules::effect_owner::{self, LedgerEntry, Outcome};
use eukhe_bend::rules::irreversible::{self, Entry};
use eukhe_chord::context::{await_with_context, Context};
use eukhe_chord::delta::Draft;
use eukhe_chord::json::{from_json, to_json, JsonValue};
use serde::{Deserialize, Serialize};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

pub use eukhe_types::effects::{
  EffectKind, EffectResolution, RanEffect, RanEffectDraft, RunReport, UnknownCause, UnknownEffect,
};

use crate::documents::{ConversationDoc, DocDefinition};
use crate::harness::Harness;
use crate::session::{CommitListener, SessionError, SessionResult, Tx, Unsubscribe};
use crate::types::{
  CommitChange, CommitPublication, ConversationId, DocumentCommitChange, DocumentIdentity,
  LatestFork,
};

pub const RESOLVED_KEPT: usize = 64;

const EFFECTS_DOC_KIND: &str = "eukhe.effects";

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EffectsState {
  pub unknown: Vec<UnknownEffect>,
  #[serde(default)]
  pub run: u64,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub run_key: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub root: Option<String>,
  #[serde(default, skip_serializing_if = "Vec::is_empty")]
  pub ran: Vec<RanEffect>,
}

/// The `eukhe.effects` document token.
pub static EFFECTS_DOC: ConversationDoc<EffectsState> = if let Ok(token) = ConversationDoc::define(
  DocDefinition {
    kind: EFFECTS_DOC_KIND,
    version: 1,
    initial: EffectsState::default,
    migrate: None,
    checkpoint_when: Some(|_, _, _| true),
  },
  LatestFork::Initial,
) {
  token
} else {
  panic!("eukhe.effects has a valid version")
};

fn index(at: usize) -> SessionResult<i64> {
  i64::try_from(at).map_err(|_| SessionError::error("An effect ledger index past i64"))
}

async fn ledger_draft(
  tx: &Tx,
  conversation_id: ConversationId,
) -> SessionResult<(Draft, EffectsState)> {
  let ledger = tx.doc(&EFFECTS_DOC, conversation_id).await?;
  let state = from_json(&ledger.value()?)?;
  Ok((ledger, state))
}

async fn unknown_draft(
  tx: &Tx,
  conversation_id: ConversationId,
) -> SessionResult<(Draft, Vec<UnknownEffect>)> {
  let unknown = tx
    .doc(&EFFECTS_DOC, conversation_id)
    .await?
    .child("unknown")?;
  let held = from_json(&unknown.value()?)?;
  Ok((unknown, held))
}

/// # Errors
pub async fn note_unknown(
  tx: &Tx,
  conversation_id: ConversationId,
  effect: &UnknownEffect,
) -> SessionResult<()> {
  let (doc, state) = ledger_draft(tx, conversation_id).await?;
  if state.unknown.iter().any(|noted| noted.id == effect.id) {
    return Ok(());
  }
  let unknown = doc.child("unknown")?;
  let mut resolved = state
    .unknown
    .iter()
    .enumerate()
    .filter(|(_, noted)| noted.resolution.is_some())
    .take(RESOLVED_KEPT);
  if let Some((oldest, _)) = resolved.next() {
    if 1 + resolved.count() == RESOLVED_KEPT {
      unknown.splice(index(oldest)?, 1, Vec::<JsonValue>::new())?;
    }
  }
  let noted = UnknownEffect {
    settled_run: Some(state.run),
    ..effect.clone()
  };
  unknown.push([to_json(&noted)?])?;
  Ok(())
}

/// # Errors
pub async fn resolve_unknown(
  tx: &Tx,
  conversation_id: ConversationId,
  id: &str,
  resolution: EffectResolution,
) -> SessionResult<Option<UnknownEffect>> {
  let (unknown, held) = unknown_draft(tx, conversation_id).await?;
  let Some((at, entry)) = held
    .into_iter()
    .enumerate()
    .find(|(_, noted)| noted.id == id && noted.resolution.is_none())
  else {
    return Ok(None);
  };
  let resolved = UnknownEffect {
    resolution: Some(resolution),
    ..entry
  };
  unknown.splice(index(at)?, 1, [to_json(&resolved)?])?;
  Ok(Some(resolved))
}

/// # Errors
pub async fn unknown_effects(
  tx: &Tx,
  conversation_id: ConversationId,
) -> SessionResult<Vec<UnknownEffect>> {
  unknown_draft(tx, conversation_id)
    .await
    .map(|(_, held)| held)
}

/// # Errors
pub async fn effects_state(
  tx: &Tx,
  conversation_id: ConversationId,
) -> SessionResult<EffectsState> {
  ledger_draft(tx, conversation_id)
    .await
    .map(|(_, state)| state)
}

/// # Errors
pub async fn begin_run(tx: &Tx, conversation_id: ConversationId, key: &str) -> SessionResult<u64> {
  let (ledger, state) = ledger_draft(tx, conversation_id).await?;
  if state.run_key.as_deref() == Some(key) {
    return Ok(state.run);
  }
  let run = state.run + 1;
  ledger.set("run", to_json(&run)?)?;
  ledger.set("runKey", to_json(&key)?)?;
  Ok(run)
}

fn ran_number(id: &str) -> Option<u64> {
  id.strip_prefix('e')?.parse().ok()
}

fn ran_entries(ran: &[RanEffect]) -> SessionResult<Vec<Entry>> {
  ran
    .iter()
    .map(|effect| {
      let n = ran_number(&effect.id).ok_or_else(|| {
        SessionError::error(format!("the effect ledger has a bad id {}", effect.id))
      })?;
      Ok(Entry {
        n,
        key: effect.key.clone(),
        run: effect.run,
      })
    })
    .collect()
}

fn ledger_entries(ran: &[RanEffect]) -> SessionResult<Vec<LedgerEntry<'_>>> {
  ran
    .iter()
    .map(|effect| {
      let id = ran_number(&effect.id).ok_or_else(|| {
        SessionError::error(format!("the effect ledger has a bad id {}", effect.id))
      })?;
      Ok(LedgerEntry {
        id,
        origin: effect.session_id.as_ref(),
        agent: effect.agent.as_deref(),
        key: &effect.key,
      })
    })
    .collect()
}

fn refusal_text(why: u64) -> &'static str {
  match why {
    0 => "the effect ledger belongs to another root",
    1 => "an effect needs a positive root run",
    2 => "a root effect names no agent and a subagent effect names one",
    3 => "the effect key is already recorded for another origin or agent",
    _ => "the effect owner core refused the record",
  }
}

fn core_error(error: &eukhe_bend::Error) -> SessionError {
  SessionError::error(format!("the effect ledger's core call failed: {error}"))
}

/// # Errors
pub async fn record_ran(
  tx: &Tx,
  conversation_id: ConversationId,
  root_session_id: &str,
  draft: RanEffectDraft,
  run: u64,
) -> SessionResult<RanEffect> {
  let (ledger, state) = ledger_draft(tx, conversation_id).await?;
  let existing = ledger_entries(&state.ran)?;
  let ledger_root = state.root.as_deref().unwrap_or(root_session_id);
  let outcome = effect_owner::admit(
    ledger_root,
    root_session_id,
    run,
    draft.session_id.as_ref(),
    draft.agent.as_deref(),
    &draft.key,
    &existing,
  )
  .map_err(|error| core_error(&error))?;
  match outcome {
    Outcome::Known(number) => state
      .ran
      .into_iter()
      .find(|effect| ran_number(&effect.id) == Some(number))
      .ok_or_else(|| SessionError::error("the core named a ran effect the ledger lacks")),
    Outcome::New(number) => {
      let effect = draft.recorded(number, run);
      if !ledger.has("ran")? {
        ledger.set("ran", JsonValue::array())?;
      }
      if state.root.is_none() {
        ledger.set("root", to_json(root_session_id)?)?;
      }
      ledger.child("ran")?.push([to_json(&effect)?])?;
      Ok(effect)
    }
    Outcome::Refused(why) => Err(SessionError::error(refusal_text(why))),
  }
}

/// # Errors
pub fn run_report(state: &EffectsState, run: u64) -> SessionResult<RunReport> {
  let entries = ran_entries(&state.ran)?;
  let numbers = irreversible::this_run(&entries, run).map_err(|error| core_error(&error))?;
  let ran = numbers
    .iter()
    .map(|number| {
      state
        .ran
        .iter()
        .find(|effect| ran_number(&effect.id) == Some(*number))
        .cloned()
        .ok_or_else(|| SessionError::error("the core named a ran effect the ledger lacks"))
    })
    .collect::<SessionResult<Vec<_>>>()?;
  Ok(RunReport {
    ran,
    unknown: eukhe_types::effects::treated_not_run(&state.unknown, run)
      .cloned()
      .collect(),
  })
}

/// # Errors
pub async fn read_effects_state(
  harness: &Harness,
  conversation_id: ConversationId,
  cx: &Context,
) -> SessionResult<EffectsState> {
  if let Some(value) = harness.snapshot(&EFFECTS_DOC, conversation_id, cx).await? {
    Ok(from_json(&JsonValue::Object(value))?)
  } else {
    Ok(EffectsState::default())
  }
}

/// # Errors
pub async fn read_unknown_effects(
  harness: &Harness,
  conversation_id: ConversationId,
  cx: &Context,
) -> SessionResult<Vec<UnknownEffect>> {
  Ok(
    read_effects_state(harness, conversation_id, cx)
      .await?
      .unknown,
  )
}

/// # Errors
pub async fn read_ran_effects(
  harness: &Harness,
  conversation_id: ConversationId,
  cx: &Context,
) -> SessionResult<Vec<RanEffect>> {
  Ok(read_effects_state(harness, conversation_id, cx).await?.ran)
}

pub struct LedgerUpdates<T> {
  receiver: mpsc::UnboundedReceiver<Vec<T>>,
  unsubscribe: Unsubscribe,
  task: JoinHandle<()>,
}

pub type UnknownEffectUpdates = LedgerUpdates<UnknownEffect>;

pub type RanEffectUpdates = LedgerUpdates<RanEffect>;

impl<T> LedgerUpdates<T> {
  pub async fn next(&mut self) -> Option<Vec<T>> {
    self.receiver.recv().await
  }
}

impl<T> Drop for LedgerUpdates<T> {
  fn drop(&mut self) {
    self.unsubscribe.unsubscribe();
    self.task.abort();
  }
}

fn changes_effects(publication: &CommitPublication, conversation_id: ConversationId) -> bool {
  publication.changes.iter().any(|change| match change {
    CommitChange::Document(
      DocumentCommitChange::Document {
        record,
        conversation_id: Some(owner),
        ..
      }
      | DocumentCommitChange::Copy {
        record,
        conversation_id: owner,
        ..
      },
    ) => record.kind() == EFFECTS_DOC_KIND && *owner == conversation_id,
    CommitChange::Document(DocumentCommitChange::Document {
      conversation_id: None,
      ..
    })
    | CommitChange::Conversation(_)
    | CommitChange::Entry(_)
    | CommitChange::Task(_)
    | CommitChange::Submission(_) => false,
  })
}

/// # Errors
pub fn watch_unknown_effects(
  harness: &Harness,
  conversation_id: ConversationId,
  cx: &Context,
) -> SessionResult<UnknownEffectUpdates> {
  watch_ledger(harness, conversation_id, cx, |ledger| ledger.unknown)
}

/// # Errors
pub fn watch_ran_effects(
  harness: &Harness,
  conversation_id: ConversationId,
  cx: &Context,
) -> SessionResult<RanEffectUpdates> {
  watch_ledger(harness, conversation_id, cx, |ledger| ledger.ran)
}

fn watch_ledger<T>(
  harness: &Harness,
  conversation_id: ConversationId,
  cx: &Context,
  pick: fn(EffectsState) -> Vec<T>,
) -> SessionResult<LedgerUpdates<T>>
where
  T: Clone + PartialEq + Send + 'static,
{
  let (ticks, mut ticked) = mpsc::unbounded_channel::<()>();
  let listener: CommitListener = Arc::new(move |publication, _| {
    if changes_effects(publication, conversation_id) {
      let _ = ticks.send(());
    }
  });
  let unsubscribe = harness.subscribe_commits(listener)?;
  let (sender, receiver) = mpsc::unbounded_channel();
  let reader = harness.clone();
  let cx = cx.clone();
  let task = tokio::spawn(async move {
    let mut sent: Option<Vec<T>> = None;
    loop {
      let Ok(ledger) = read_effects_state(&reader, conversation_id, &cx).await else {
        return;
      };
      let list = pick(ledger);
      if sent.as_ref() != Some(&list) {
        sent = Some(list.clone());
        if sender.send(list).is_err() {
          return;
        }
      }
      if !matches!(await_with_context(ticked.recv(), &cx).await, Ok(Some(()))) {
        return;
      }
      while ticked.try_recv().is_ok() {}
    }
  });
  Ok(LedgerUpdates {
    receiver,
    unsubscribe,
    task,
  })
}
