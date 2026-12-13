//! Document copies selected by one conversation fork.

use std::collections::HashSet;

use eukhe_chord::context::Context;

use crate::documents::address_id;
use crate::storage::record_address;
use crate::types::{
    ConversationId, Cursor, DocumentCopySource, DocumentCreate, DocumentFork, DocumentId,
    DocumentPoint, DocumentQuery, DocumentRecordScope, DocumentScope, EntryId, Storage,
};

use super::error::{SessionError, SessionResult};

const SCAN_PAGE_SIZE: usize = 256;

/// One definition-free document copy to create with a forked conversation.
#[derive(Clone, Debug)]
pub(crate) struct ForkDocumentCopy {
    pub(crate) record: DocumentCreate,
    pub(crate) source: DocumentCopySource,
}

/// Select every persisted conversation document copied by one fork.
pub(crate) async fn prepare_fork_document_copies(
    storage: &dyn Storage,
    parent_conversation_id: ConversationId,
    at: EntryId,
    child_conversation_id: ConversationId,
    cx: &Context,
) -> SessionResult<Vec<ForkDocumentCopy>> {
    let Some(entry) = storage.entry_in(parent_conversation_id, at, cx).await? else {
        return Err(SessionError::error(format!(
            "Entry {at} is not visible from conversation {parent_conversation_id}"
        )));
    };

    let mut copies = Vec::new();
    let mut copied_addresses = HashSet::new();
    for (conversation_id, at, policy) in [
        (
            entry.entry.conversation_id,
            DocumentPoint::At(entry.commit_seq),
            DocumentFork::AsOf,
        ),
        (
            parent_conversation_id,
            DocumentPoint::Current,
            DocumentFork::Current,
        ),
    ] {
        let query = DocumentQuery {
            scope: DocumentScope::Conversation { conversation_id },
            at,
            kind: None,
        };
        let mut cursor: Option<Cursor> = None;
        loop {
            let page = storage
                .scan_documents(&query, SCAN_PAGE_SIZE, cursor.as_ref(), cx)
                .await?;
            for source in page.items {
                let DocumentRecordScope::Conversation { semantics, .. } = source.scope else {
                    continue;
                };
                if semantics.fork() != policy {
                    continue;
                }
                let id = DocumentId::from_number(storage.mint_id().await?);
                let record = DocumentCreate {
                    id,
                    kind: source.kind,
                    key: source.key,
                    scope: DocumentRecordScope::Conversation {
                        conversation_id: child_conversation_id,
                        semantics,
                    },
                };
                let copy_address = address_id(&record_address(&record));
                if !copied_addresses.insert(copy_address) {
                    let member = record.key.map_or_else(
                        || record.kind.clone(),
                        |key| format!("{}/{key}", record.kind),
                    );
                    return Err(SessionError::error(format!(
                        "Fork selects multiple source documents for {member}"
                    )));
                }
                copies.push(ForkDocumentCopy {
                    record,
                    source: DocumentCopySource { id: source.id, at },
                });
            }
            cursor = page.next;
            if cursor.is_none() {
                break;
            }
        }
    }
    Ok(copies)
}
