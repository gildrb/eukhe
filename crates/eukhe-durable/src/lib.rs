//! Rust port of `@earendil-works/pi-durable` 1.0.4, with parts of 1.1 and 1.2
//! ported (1.2 compaction, scheduler, inbox, input-entry, and document-cache
//! changes, and the 1.2 `codemode` tool), a durable agent harness.
//! Conversations, model turns, tool calls, and application state are
//! committed to storage before anything is shown. If the process dies
//! mid-turn, reopening the storage picks the work up where it stopped.
//!
//! The crate's future-returning APIs keep `#[must_use]`: 1.98/1.99's clippy
//! asks for it (`must_use_candidate`); 1.100's `double_must_use` rejects it
//! once `BoxFuture` is already `must_use`.
#![allow(clippy::double_must_use)]

pub mod codemode;
pub mod documents;
pub mod entries;
pub mod env;
pub mod errors;
pub mod harness;
pub mod ids;
pub mod search;
pub mod session;
pub mod storage;
pub mod tasks;
#[cfg(feature = "testing")]
pub mod testing;
pub mod tree;
pub mod types;
