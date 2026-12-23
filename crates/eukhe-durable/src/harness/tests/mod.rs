pub(crate) mod chat_support;
pub(crate) mod commit_hook;
mod events;
mod registry;
pub(crate) mod support;
mod task_graph;
pub(crate) mod task_support;
mod view;
// HarnessCore tests.
mod context;
mod context_kept;
mod conversations;
mod document_retention;
mod inbox;
mod inspect;
mod lifecycle;
mod ownership;
mod submissions;
// HarnessCompaction tests.
mod compaction;
// StorageFailureTests.
mod storage_failure;
