#[cfg(doctest)]
pub mod compile_checks;
mod documents;
mod ids;
pub(crate) mod json_serde;
mod readers;
mod storage;
mod submissions;
mod tasks;
#[cfg(test)]
mod tests;
mod transcript;

/// JSON object used as the root of every durable document.
pub use eukhe_chord::json::JsonObject;

pub use documents::{
  CheckpointInfo, ConversationSemantics, DocumentAddress, DocumentBase, DocumentContent,
  DocumentCopySource, DocumentCreate, DocumentDelta, DocumentFork, DocumentHistory,
  DocumentIdentity, DocumentPoint, DocumentRecord, DocumentRecordScope, DocumentScope,
  DocumentSemantics, LatestFork, RewindableFork, StoredDocument,
};
pub use ids::{
  ConversationId, DocumentId, DurableId, EntryId, Seq, SubmissionId, TaskId, ROOT_CONVERSATION_ID,
};
pub(crate) use readers::DocumentSource;
pub use readers::{DocumentObserver, DocumentObserverExt, DocumentReader, DocumentReaderExt};
pub use storage::{
  CommitChange, CommitPublication, ConversationQuery, Cursor, DocumentCommitChange, DocumentQuery,
  EntryQuery, Page, ScanOrder, Storage, StorageWrite, StoredEntry, SubmissionQuery, TaskQuery,
};
pub use submissions::{
  InputSubmission, SubmissionCreate, SubmissionRecord, SubmissionSettlement, SubmissionState,
  SubmissionStatus, SubmissionType, WriteSubmission,
};
pub use tasks::{
  AnyTaskRecord, JoinPolicy, TaskAbortReason, TaskOptions, TaskOutcome, TaskOutcomeError,
  TaskOutcomeStatus, TaskOwnership, TaskRecord, TaskState, TaskStatus,
};
pub use transcript::{
  ContextEdit, ContextEditAction, ConversationOwner, ConversationOwnership, ConversationParent,
  ConversationRecord, EntryData, EntryDraft, EntryHead, EntryRecord, NoData, TypedEntry,
  TypedEntryDraft,
};
