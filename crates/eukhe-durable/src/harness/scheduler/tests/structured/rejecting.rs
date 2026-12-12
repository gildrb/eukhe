//! TS `class Failing extends ControlledStorage`: fails, once, the commit
//! that finalizes the armed task.

use std::sync::{Arc, Mutex, PoisonError};

use eukhe_chord::context::Context;
use futures::future::BoxFuture;
use futures::FutureExt;

use crate::errors::StorageError;
use crate::storage::MemoryStorage;
use crate::types::{Seq, Storage, StorageWrite, TaskId, TaskStatus};

/// Memory storage that fails the commit writing the armed task's terminal
/// record with `disk gone`, then disarms.
pub(super) struct Failing {
    inner: MemoryStorage,
    reject: Mutex<Option<TaskId>>,
}

impl Failing {
    pub(super) fn new() -> Arc<Self> {
        Arc::new(Self {
            inner: MemoryStorage::new(),
            reject: Mutex::new(None),
        })
    }

    /// TS `reject = id`.
    pub(super) fn arm(&self, id: TaskId) {
        *self.reject.lock().unwrap_or_else(PoisonError::into_inner) = Some(id);
    }

    /// Reopen after `close()`, keeping every committed record.
    pub(super) fn reopen(self: &Arc<Self>) -> Arc<Self> {
        self.inner.reopen();
        Arc::clone(self)
    }
}

/// The failure `Failing` returns.
#[derive(Debug, thiserror::Error)]
#[error("disk gone")]
pub(super) struct DiskGone;

impl crate::storage::intercept::Intercept for Failing {
    fn inner(&self) -> &dyn Storage {
        &self.inner
    }

    fn on_commit<'a>(
        &'a self,
        writes: &'a [StorageWrite],
        cx: &'a Context,
    ) -> BoxFuture<'a, Result<Seq, StorageError>> {
        let finalizes = {
            let mut reject = self.reject.lock().unwrap_or_else(PoisonError::into_inner);
            let finalizes = reject.is_some_and(|id| {
                writes.iter().any(|write| {
                    matches!(write, StorageWrite::Task { value }
                        if value.id == id && value.state.status() == TaskStatus::Terminal)
                })
            });
            if finalizes {
                *reject = None;
            }
            finalizes
        };
        if finalizes {
            return futures::future::ready(Err(StorageError::failed(DiskGone))).boxed();
        }
        self.inner.commit(writes, cx)
    }
}
