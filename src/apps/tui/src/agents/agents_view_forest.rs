use serde_json::Value;

use crate::agents::agents_view_state::Section;

mod lineage;
mod rows;
mod selection;
mod summary;

pub use lineage::{compute_rollups, has_session_children, scope_ancestors, scope_to_subtree};
pub(crate) use lineage::{record_parents, resolve_scope, ScopeRoot};
pub(crate) use rows::build_rows;
pub(crate) use selection::ancestor_rows;
pub use selection::{ancestor_session_ids, resolve_selection};
pub use summary::{selection_key, session_title, summary_identity};
pub(crate) use summary::{session_model, NO_MESSAGES_PLACEHOLDER};

pub(crate) enum SessionTarget<'a> {
  Live(&'a str),
  Saved(&'a str),
}

impl<'a> SessionTarget<'a> {
  pub(crate) fn from_summary(summary: &'a Value) -> Option<Self> {
    summary::get_str(summary, "activeSessionId")
      .map(Self::Live)
      .or_else(|| summary::get_str(summary, "sessionFile").map(Self::Saved))
  }
}

#[derive(Debug, Clone, PartialEq)]
pub struct AgentsViewScope {
  pub session_id: Option<String>,
  pub active_session_id: Option<String>,
  pub session_name: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AgentsViewRow {
  pub kind: RowKind,
  pub section: Section,
  pub identity: String,
  pub parent_identity: Option<String>,
  pub summary: Value,
  pub title: String,
  pub model: String,
  pub cost: f64,
  pub age: String,
  pub depth: usize,
  pub guide: Option<String>,
  pub descendant_count: usize,
  pub running_subagent_count: usize,
  pub expanded: bool,
  pub has_spawn_code: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowKind {
  Agent,
  SubagentSummary,
  Subagent,
  Code,
}

pub(crate) const SUMMARY_ROW_PREFIX: &str = "subagents:";

pub(crate) fn is_summary_row_identity(identity: &str) -> bool {
  identity.starts_with(SUMMARY_ROW_PREFIX)
}

impl AgentsViewRow {
  pub(crate) fn has_session_field(&self) -> bool {
    self.summary.get("activeSessionId").is_some() || self.summary.get("sessionFile").is_some()
  }

  #[must_use]
  pub fn selectable(&self) -> bool {
    match self.kind {
      RowKind::Code => false,
      RowKind::Agent | RowKind::SubagentSummary | RowKind::Subagent => true,
    }
  }

  #[must_use]
  pub(crate) fn program_owner(&self) -> Option<&str> {
    match self.kind {
      RowKind::SubagentSummary => self.parent_identity.as_deref(),
      RowKind::Agent | RowKind::Subagent => Some(self.identity.as_str()),
      RowKind::Code => None,
    }
  }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct SelectionKey {
  pub session_id: Option<String>,
  pub active_session_id: Option<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Rollup {
  pub cost: f64,
  pub descendants: f64,
  pub descendant_count: usize,
}

#[cfg(test)]
mod tests;
