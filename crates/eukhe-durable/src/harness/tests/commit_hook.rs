//! Storage whose commits pass through an async hook first (the TS tests'
//! `MemoryStorage` subclasses that override `commit`, and their patched
//! `storage.commit`). Every other call goes straight to the inner storage.

use std::sync::Arc;

use eukhe_chord::context::Context;
use futures::future::BoxFuture;
use futures::FutureExt;

use crate::errors::StorageError;
use crate::types::{Seq, Storage, StorageWrite};

/// Runs before each commit reaches the inner storage, with its writes; an
/// error fails the commit without storing it.
pub(crate) type CommitHook =
    Arc<dyn Fn(&[StorageWrite]) -> BoxFuture<'static, Result<(), StorageError>> + Send + Sync>;

/// Storage whose commits await [`CommitHook`] first.
pub(crate) struct CommitHooked {
    inner: Arc<dyn Storage>,
    hook: CommitHook,
}

impl CommitHooked {
    pub(crate) fn new(inner: Arc<dyn Storage>, hook: CommitHook) -> Arc<Self> {
        Arc::new(Self { inner, hook })
    }
}

impl crate::storage::intercept::Intercept for CommitHooked {
    fn inner(&self) -> &dyn Storage {
        self.inner.as_ref()
    }

    fn on_commit<'a>(
        &'a self,
        writes: &'a [StorageWrite],
        cx: &'a Context,
    ) -> BoxFuture<'a, Result<Seq, StorageError>> {
        let before = (self.hook)(writes);
        async move {
            before.await?;
            self.inner.commit(writes, cx).await
        }
        .boxed()
    }
}
