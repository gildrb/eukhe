//! Storage backends implementing [`Storage`](crate::types::Storage): the
//! in-memory reference store and JSONL files.

mod common;
#[cfg(test)]
pub(crate) mod intercept;
pub mod jsonl;
mod memory;
mod scan;

pub use memory::{MemoryStorage, PreparedMemoryCommit};

use crate::types::{
    DocumentAddress, DocumentCreate, DocumentId, DocumentIdentity, DocumentRecordScope,
    StoredDocument,
};

/// Exact logical address identity (TS `addressKey`): kind, scope, and
/// singleton (`None`) or family member key.
pub(crate) fn record_address(record: &impl DocumentIdentity) -> DocumentAddress {
    DocumentAddress {
        kind: record.kind().to_owned(),
        scope: record.record_scope().scope(),
        key: record.key().map(str::to_owned),
    }
}

/// An untouched fork copies the stored base; an acquired one first migrates
/// it. Both require the same conversation document and lifetime policy.
pub(crate) fn checked_copy_source(
    id: DocumentId,
    stored: Option<StoredDocument>,
    record: &DocumentCreate,
) -> Result<StoredDocument, String> {
    let stored = stored.ok_or_else(|| format!("Fork source document {id} cannot be read"))?;
    let source = &stored.record;
    if !matches!(source.scope, DocumentRecordScope::Conversation { .. })
        || source.scope.semantics() != record.scope.semantics()
        || source.kind != record.kind
        || source.key != record.key
    {
        return Err(format!(
            "Fork source document {id} does not match the copied record"
        ));
    }
    Ok(stored)
}

/// Durable storage for the crate's tests: a JSONL directory that survives a
/// simulated restart.
#[cfg(test)]
pub(crate) mod test_support {
    use std::path::{Path, PathBuf};
    use std::sync::Arc;

    use eukhe_chord::context::BACKGROUND_CONTEXT;

    use super::jsonl::{open_native_jsonl_storage, JsonlStorageOptions};
    use crate::types::Storage;

    /// A fresh directory (removed when the guard drops) and the storage
    /// directory inside it.
    pub(crate) fn store_path() -> (tempfile::TempDir, PathBuf) {
        let directory = tempfile::tempdir().expect("create a temp dir");
        let path = directory.path().join("session");
        (directory, path)
    }

    /// Open, or reopen after a close, the JSONL storage at `path`.
    pub(crate) async fn jsonl(path: &Path) -> Arc<dyn Storage> {
        let path = path.to_str().expect("a UTF-8 temp path");
        Arc::new(
            open_native_jsonl_storage(path, &BACKGROUND_CONTEXT, JsonlStorageOptions::default())
                .await
                .expect("open the JSONL storage"),
        )
    }
}
