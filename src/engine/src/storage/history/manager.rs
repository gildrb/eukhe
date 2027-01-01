use std::collections::HashMap;
use std::path::{Path, PathBuf};

use eukhe_types::session::{
  AgentMessage, ChildUsageOrigin, EntryBase, FileEntry, GitContext, SessionHeader, SessionState,
  SessionStateStatus,
};

use super::{
  generate_id, migrate_to_current_version, parse_session_entries, CURRENT_SESSION_VERSION,
};

#[cfg(test)]
mod tests;

mod append;

mod index;

mod queries;
use super::{context_for, SessionContext};

mod lifecycle;
use super::window;

mod ids;
use ids::create_session_id;
pub use ids::{format_iso, format_iso_now, get_session_file_path};

mod header;
pub use header::read_session_header;
pub(crate) use header::read_session_header_checked;
use header::{is_valid_rlm_depth, root_rlm_depth_from_env};

mod git;
pub use git::capture_git_context;

mod load;
pub use load::load_entries_from_file;

#[derive(Default)]
pub struct NewSessionOptions {
  pub id: Option<String>,
  pub parent_session: Option<String>,
  pub rlm_depth: Option<u64>,
}

pub struct SessionManager {
  session_id: String,
  session_file: Option<PathBuf>,
  cwd: PathBuf,
  append_ownership: super::window::AppendOwnership,
  file_entries: Vec<FileEntry>,
  window: Option<super::window::WindowedSessionStore>,
  by_id: HashMap<String, usize>,
  labels_by_id: HashMap<String, String>,
  leaf_id: Option<String>,
}
