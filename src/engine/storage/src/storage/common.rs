use eukhe_bend::rules::scan;
use eukhe_bend::{expect_core, Entry};

use crate::errors::StorageError;
use crate::types::{
  AnyTaskRecord, ConversationRecord, ConversationSemantics, Cursor, DocumentPoint, DocumentRecord,
  DocumentRecordScope, EntryRecord, ScanOrder, SubmissionRecord,
};

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub(crate) struct StorageFailure(pub(crate) String);

pub(crate) fn failure(message: impl Into<String>) -> StorageError {
  StorageError::failed(StorageFailure(message.into()))
}

#[derive(Debug, Clone, thiserror::Error)]
#[error("{message}")]
pub(crate) struct CausedFailure {
  message: String,
  #[source]
  cause: StorageError,
}

pub(crate) fn failure_with_cause(message: impl Into<String>, cause: StorageError) -> StorageError {
  StorageError::failed(CausedFailure {
    message: message.into(),
    cause,
  })
}

pub(crate) trait PageItem {
  fn page_id(&self) -> u64;
}

impl PageItem for ConversationRecord {
  fn page_id(&self) -> u64 {
    self.id.get()
  }
}

impl PageItem for EntryRecord {
  fn page_id(&self) -> u64 {
    self.id.get()
  }
}

impl PageItem for AnyTaskRecord {
  fn page_id(&self) -> u64 {
    self.id.get()
  }
}

impl PageItem for SubmissionRecord {
  fn page_id(&self) -> u64 {
    self.id.get()
  }
}

impl PageItem for DocumentRecord {
  fn page_id(&self) -> u64 {
    self.id.get()
  }
}

pub(crate) fn cursor_id(cursor: Option<&Cursor>) -> Result<Option<i64>, StorageError> {
  let (read, after) = super::scan::cursor_after(cursor);
  match expect_core(Entry::Scan, scan::cursor_id(read)) {
    scan::Id::Absent => Ok(None),
    scan::Id::After => Ok(after),
    scan::Id::Refused(text) => Err(StorageError::request(text)),
  }
}

pub(crate) fn page<'a, T: PageItem + Clone + 'a>(
  mut values: impl Iterator<Item = &'a T>,
  limit: usize,
  order: ScanOrder,
) -> crate::types::Page<T> {
  let items: Vec<T> = values.by_ref().take(limit).cloned().collect();
  let next = values
    .next()
    .and_then(|_| items.last())
    .map(|last| super::scan::next_cursor(last.page_id(), order));
  crate::types::Page { items, next }
}

pub(crate) fn is_alive_at(record: &DocumentRecord, at: DocumentPoint) -> bool {
  match at {
    DocumentPoint::Current => record.retired_at.is_none(),
    DocumentPoint::At(at) => {
      record.created_at <= at && record.retired_at.is_none_or(|retired| at < retired)
    }
  }
}

pub(crate) fn is_current_only(scope: DocumentRecordScope) -> bool {
  !matches!(
    scope,
    DocumentRecordScope::Conversation {
      semantics: ConversationSemantics::Rewindable(_),
      ..
    }
  )
}
