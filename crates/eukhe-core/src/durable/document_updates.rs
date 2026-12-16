//! One conversation document, read at subscription and after matching commits.
use std::future::Future;
use std::sync::Arc;

use eukhe_chord::context::{await_with_context, Context};
use eukhe_durable::harness::Harness;
use eukhe_durable::session::{CommitListener, SessionResult, Unsubscribe};
use eukhe_durable::types::{
    CommitChange, CommitPublication, ConversationId, DocumentCommitChange, DocumentIdentity,
};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

/// The public snapshot derived from one conversation document kind.
/// Read the latest committed value, including the absent document's default.
pub(super) trait Snapshot: Clone + PartialEq + Send + 'static {
    const KIND: &'static str;
    fn read(
        harness: &Harness,
        id: ConversationId,
        cx: &Context,
    ) -> impl Future<Output = SessionResult<Self>> + Send;
}

/// Changed values only. Dropping the receiver stops the subscription.
pub struct DocumentUpdates<T> {
    receiver: mpsc::UnboundedReceiver<T>,
    unsubscribe: Unsubscribe,
    task: JoinHandle<()>,
}

impl<T> DocumentUpdates<T> {
    /// Ends when the session closes, the context is cancelled or a read fails.
    pub async fn next(&mut self) -> Option<T> {
        self.receiver.recv().await
    }
}

impl<T> Drop for DocumentUpdates<T> {
    fn drop(&mut self) {
        self.unsubscribe.unsubscribe();
        self.task.abort();
    }
}

pub(super) fn changes_document(
    kinds: &[&str],
    publication: &CommitPublication,
    conversation_id: ConversationId,
) -> bool {
    publication.changes.iter().any(|change| match change {
        CommitChange::Document(DocumentCommitChange::Document {
            record,
            conversation_id: owner,
            ..
        }) => kinds.contains(&record.kind()) && *owner == Some(conversation_id),
        CommitChange::Document(DocumentCommitChange::Copy {
            record,
            conversation_id: owner,
            ..
        }) => kinds.contains(&record.kind()) && *owner == conversation_id,
        CommitChange::Conversation(_)
        | CommitChange::Entry(_)
        | CommitChange::Task(_)
        | CommitChange::Submission(_) => false,
    })
}

pub(super) fn watch<T: Snapshot>(
    harness: &Harness,
    conversation_id: ConversationId,
    cx: &Context,
) -> SessionResult<DocumentUpdates<T>> {
    // One pending tick covers every commit before the next snapshot read.
    let (ticks, mut ticked) = mpsc::channel(1);
    let listener: CommitListener = Arc::new(move |publication, _| {
        if changes_document(&[T::KIND], publication, conversation_id) {
            // Full means already scheduled; closed means the reader stopped.
            let _ = ticks.try_send(());
        }
    });
    let unsubscribe = harness.subscribe_commits(listener)?;
    let (sender, receiver) = mpsc::unbounded_channel();
    let reader = harness.clone();
    let cx = cx.clone();
    let task = tokio::spawn(async move {
        let mut last: Option<T> = None;
        loop {
            let Ok(state) = T::read(&reader, conversation_id, &cx).await else {
                return;
            };
            if last.as_ref() != Some(&state) {
                last = Some(state.clone());
                if sender.send(state).is_err() {
                    return;
                }
            }
            match await_with_context(ticked.recv(), &cx).await {
                Ok(Some(())) => {}
                Ok(None) | Err(_) => return,
            }
        }
    });
    Ok(DocumentUpdates {
        receiver,
        unsubscribe,
        task,
    })
}
