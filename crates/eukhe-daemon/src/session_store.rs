use anyhow::{anyhow, Context, Result};
use eukhe_types::ai::Usage;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::borrow::Cow;
use std::collections::HashMap;
use std::fs;
// `BufRead` re-exports to the session-store children through this facade
// (the split children import it via `super`).
#[allow(unused_imports)]
use std::io::{BufRead, Read, Write};
use std::path::{Path, PathBuf};

#[cfg(test)]
#[path = "session_store_info_tests.rs"]
mod info_tests;
#[cfg(test)]
#[path = "session_store_stream_tests.rs"]
mod stream_tests;

#[cfg(test)]
#[path = "session_store_window_tests.rs"]
mod window_tests;

mod entry_type;
pub use entry_type::EntryType;

mod index;

#[cfg(test)]
use index::fold_child_usage_attributions;

mod read;

pub use read::{
  is_valid_session_file, parse_session_entries, read_session_header, read_session_header_bounded,
  session_file_name, SESSION_LIST_HEADER_READ_MAX_BYTES,
};
pub(crate) use read::{
  read_first_line_bounded, read_first_line_bounded_from, session_header_value,
};

#[cfg(test)]
mod write;

pub use read::session_header_line;

mod view;

use view::{message_text, normalize_state_status};

#[cfg(test)]
use crate::types::message_role;

mod info;

mod info_sidecar;

mod durable_info;
pub(crate) use durable_info::storage_session_path;

pub(crate) use durable_info::{
  block_on_storage, durable_storage_of, is_durable_storage, read_durable_lineage,
  read_durable_session_info, storage_modified,
};

pub(crate) use info::read_session_info_from;
#[cfg(test)]
use info::{
  append_capped_search_text, fold_scan_entry, message_content_text, raw_string, raw_u64,
  session_info_cache, SessionInfoEntry, SessionInfoGeneration, SessionInfoScanCache,
  SessionScanAccumulator, SessionScanState, SESSION_SCAN_MAX_CACHED_STATES,
  SESSION_SCAN_RESUME_TAIL_BYTES,
};
pub use info::{
  find_most_recent_session_for_cwd, read_session_info, SessionInfo,
  SESSION_LIST_SEARCH_TEXT_MAX_CHARS,
};
pub(crate) use info_sidecar::persist_info_sidecar;

#[cfg(test)]
mod tests;

pub use eukhe_types::session::SessionHeader;

pub use crate::session_scan::list_sessions;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionEntry {
  #[serde(rename = "type")]
  pub type_: EntryType,
  pub id: String,
  #[serde(default)]
  pub parent_id: Option<String>,
  pub timestamp: String,
  #[serde(flatten)]
  pub fields: Value,
}

#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub struct MessageWindowScalars {
  pub last_timestamp_ms: Option<u64>,
  pub message_count: usize,
}

#[derive(Debug, Clone)]
pub struct SessionFile {
  pub path: PathBuf,
  pub header: SessionHeader,
  pub(crate) entries: Vec<SessionEntry>,
  pub(crate) by_id: HashMap<String, usize>,
  pub(crate) leaf_id: Option<String>,
  pub(crate) window: Option<SessionWindow>,
  pub(crate) anthropic_warning_shown: bool,
}

#[derive(Debug, Clone)]
pub(crate) struct SessionWindow {
  message_count: usize,
  first_message: Option<String>,
  loaded_entries: usize,
  boundary_model: Option<(String, String)>,
  retained_ids: std::collections::HashSet<String>,
  pub(crate) older_path_stats: eukhe_core::session::window::WindowStats,
}
