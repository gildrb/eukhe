use std::sync::Arc;

use crate::types::{
  ConversationId, DocumentBase, DocumentContent, DocumentCreate, DocumentDelta, DocumentId,
  DocumentRecord, DocumentRecordScope, EntryId, InputSubmission, StorageWrite, SubmissionRecord,
  SubmissionSettlement, SubmissionState, WriteSubmission,
};
use eukhe_bend::rules::doc_plan::{self, Content, Loaded, Plan};
use eukhe_bend::rules::submission::{self, Change, Out, Sub, Why};
use eukhe_bend::{expect_core, Entry};
use eukhe_chord::delta::{Prepared, Tracker};

use super::error::{SessionError, SessionResult};
use super::observation::Ops;
use super::transaction::{object_value, Definition, DocumentEntry, DocumentTarget, LoadedDocument};

#[derive(Clone, Debug)]
pub(super) enum SubmissionChange {
  Settle(SubmissionSettlement),
  Placed(EntryId),
}

pub(super) fn apply_submission_change(
  current: &SubmissionRecord,
  change: &SubmissionChange,
) -> SessionResult<Option<SubmissionRecord>> {
  let (asked, settlement) = match change {
    SubmissionChange::Placed(entry) => (Change::Place { entry: entry.get() }, None),
    SubmissionChange::Settle(SubmissionSettlement::Done { answer }) => (
      Change::Answer {
        answer: answer.get(),
      },
      None,
    ),
    SubmissionChange::Settle(SubmissionSettlement::Unanswered { reason, detail }) => {
      (Change::Unanswered, Some((reason, detail)))
    }
  };
  let out = submission::step(lifecycle(&current.state), asked)
    .map_err(|error| SessionError::error(error.to_string()))?;
  let next = match out {
    Out::Stays => return Ok(None),
    Out::Refused(Why::NotQueued) => {
      return Err(SessionError::error(format!(
        "Submission {} is not queued",
        current.id
      )));
    }
    Out::Refused(Why::NotPlacedInput) => {
      return Err(SessionError::error(format!(
        "Submission {} is not a placed input",
        current.id
      )));
    }
    Out::Moves(next) => next,
  };
  let state = match (next, settlement) {
    (Sub::InputQueued, _) => SubmissionState::Input(InputSubmission::Queued),
    (Sub::InputPlaced { entry }, _) => SubmissionState::Input(InputSubmission::Placed {
      entry: EntryId::from_number(entry),
    }),
    (Sub::InputAnswered { entry, answer }, _) => SubmissionState::Input(InputSubmission::Done {
      entry: EntryId::from_number(entry),
      answer: EntryId::from_number(answer),
    }),
    (Sub::InputUnanswered { entry }, Some((reason, detail))) => {
      SubmissionState::Input(InputSubmission::Unanswered {
        entry: entry.map(EntryId::from_number),
        reason: reason.clone(),
        detail: detail.clone(),
      })
    }
    (Sub::WriteQueued, _) => SubmissionState::Write(WriteSubmission::Queued),
    (Sub::WriteDone { entry }, _) => SubmissionState::Write(WriteSubmission::Done {
      entry: EntryId::from_number(entry),
    }),
    (Sub::WriteUnanswered, Some((reason, detail))) => {
      SubmissionState::Write(WriteSubmission::Unanswered {
        reason: reason.clone(),
        detail: detail.clone(),
      })
    }
    (Sub::InputUnanswered { .. } | Sub::WriteUnanswered, None) => {
      return Err(SessionError::error(format!(
        "Submission {}: the core settled it unanswered without an unanswered settlement",
        current.id
      )));
    }
  };
  Ok(Some(SubmissionRecord {
    state,
    ..current.clone()
  }))
}

fn lifecycle(state: &SubmissionState) -> Sub {
  match state {
    SubmissionState::Input(InputSubmission::Queued) => Sub::InputQueued,
    SubmissionState::Input(InputSubmission::Placed { entry }) => {
      Sub::InputPlaced { entry: entry.get() }
    }
    SubmissionState::Input(InputSubmission::Done { entry, answer }) => Sub::InputAnswered {
      entry: entry.get(),
      answer: answer.get(),
    },
    SubmissionState::Input(InputSubmission::Unanswered { entry, .. }) => Sub::InputUnanswered {
      entry: entry.map(EntryId::get),
    },
    SubmissionState::Write(WriteSubmission::Queued) => Sub::WriteQueued,
    SubmissionState::Write(WriteSubmission::Done { entry }) => {
      Sub::WriteDone { entry: entry.get() }
    }
    SubmissionState::Write(WriteSubmission::Unanswered { .. }) => Sub::WriteUnanswered,
  }
}

#[derive(Clone)]
pub(super) enum PlanRecord {
  Committed(DocumentRecord),
  New(DocumentCreate),
}

impl PlanRecord {
  pub(super) fn id(&self) -> DocumentId {
    match self {
      Self::Committed(record) => record.id,
      Self::New(record) => record.id,
    }
  }

  pub(super) fn scope(&self) -> DocumentRecordScope {
    match self {
      Self::Committed(record) => record.scope,
      Self::New(record) => record.scope,
    }
  }
}

pub(super) struct PlanChange {
  pub(super) tracker: Tracker,
  pub(super) prepared: Prepared,
  pub(super) ops: Ops,
  pub(super) version: u64,
  pub(super) loaded: Option<Arc<LoadedDocument>>,
  pub(super) definition: Option<Definition>,
}

pub(super) struct DocumentPlan {
  pub(super) address_id: String,
  pub(super) record: PlanRecord,
  pub(super) retire: bool,
  pub(super) content: Option<StorageWrite>,
  pub(super) change: Option<PlanChange>,
  pub(super) conversation_id: Option<ConversationId>,
}

pub(super) fn plan_document(document: &DocumentEntry) -> Option<DocumentPlan> {
  let target = document.target.as_ref()?;
  let address_id = document.address_id.clone();
  let retire = document.retire_on_commit;
  Some(match target {
    DocumentTarget::Created {
      record,
      version,
      tracker,
    } => {
      let prepared = document
        .prepared
        .clone()
        .expect("created documents are prepared");
      let content = DocumentBase {
        version: *version,
        value: object_value(prepared.value()),
      };
      DocumentPlan {
        address_id,
        record: PlanRecord::New(record.clone()),
        retire,
        content: Some(StorageWrite::DocumentCreate {
          record: record.clone(),
          content,
        }),
        change: Some(PlanChange {
          tracker: tracker.clone(),
          ops: Arc::from(prepared.ops()),
          prepared,
          version: *version,
          loaded: None,
          definition: None,
        }),
        conversation_id: None,
      }
    }
    DocumentTarget::ForkCopy { record, source } => DocumentPlan {
      address_id,
      record: PlanRecord::New(record.clone()),
      retire,
      content: Some(StorageWrite::DocumentCopy {
        record: record.clone(),
        source: *source,
      }),
      change: None,
      conversation_id: None,
    },
    DocumentTarget::RetireOnly(record) => DocumentPlan {
      address_id,
      record: PlanRecord::Committed(record.clone()),
      retire,
      content: None,
      change: None,
      conversation_id: None,
    },
    DocumentTarget::Loaded(loaded) => plan_loaded(document, loaded, address_id, retire),
  })
}

/// # Panics
fn plan_loaded(
  document: &DocumentEntry,
  loaded: &Arc<LoadedDocument>,
  address_id: String,
  retire: bool,
) -> DocumentPlan {
  let definition = document
    .definition
    .clone()
    .expect("loaded documents carry their definition");
  let prepared = document
    .prepared
    .clone()
    .expect("loaded documents are prepared");
  let version = definition.version();
  let id = loaded.record.id;
  let ops: Ops = Arc::from(prepared.ops());
  let written = doc_plan::content(Loaded {
    stored: loaded.stored_version(),
    version,
    staged: !ops.is_empty(),
  });
  let content = match expect_core(Entry::DocPlan, written) {
    Content::Base => Some(StorageWrite::DocumentChange {
      id,
      content: DocumentContent::Base(DocumentBase {
        version,
        value: object_value(prepared.value()),
      }),
    }),
    Content::Delta => Some(StorageWrite::DocumentChange {
      id,
      content: DocumentContent::Delta(DocumentDelta {
        version,
        ops: Arc::clone(&ops),
      }),
    }),
    Content::Kept => None,
  };
  DocumentPlan {
    address_id,
    record: PlanRecord::Committed(loaded.record.clone()),
    retire,
    content,
    change: Some(PlanChange {
      tracker: loaded.tracker.clone(),
      prepared,
      ops,
      version,
      loaded: Some(Arc::clone(loaded)),
      definition: Some(definition),
    }),
    conversation_id: None,
  }
}

pub(super) fn publishes(plan: &DocumentPlan) -> bool {
  let change = if let Some(change) = &plan.change {
    if change.loaded.is_some() {
      doc_plan::Change::Loaded
    } else {
      doc_plan::Change::Created
    }
  } else {
    doc_plan::Change::None
  };
  let asked = Plan {
    retire: plan.retire,
    change,
    writes: plan.content.is_some(),
  };
  expect_core(Entry::DocPlan, doc_plan::publishes(asked))
}
