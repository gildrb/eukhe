use super::{
  ancestor_session_ids, has_session_children, scope_ancestors, AgentsViewMode, Line, OpenedRow,
  PathBuf, RowKind, SessionSelection, Value, ANCHOR_LOADING_HINT,
};
use crate::agents_view_forest::{ancestor_rows, SessionTarget};
use crate::agents_view_state::UnifiedRecord;

impl OpenedRow {
  fn from_session(
    records: &[UnifiedRecord],
    summary: &Value,
    selection: SessionSelection,
    expanded_ancestors: Vec<String>,
    selected_row_identity: String,
  ) -> Self {
    let selected_key = crate::agents_view_forest::selection_key(summary);
    Self {
      selection,
      expanded_ancestors,
      selected_row_identity,
      has_children: has_session_children(records, &selected_key),
      selected_key,
      rlm_depth: summary
        .get("rlmDepth")
        .and_then(Value::as_u64)
        .map(|depth| depth as u32),
      status_message: None,
      cwd: summary
        .get("cwd")
        .and_then(Value::as_str)
        .filter(|cwd| !cwd.is_empty())
        .map(str::to_string),
    }
  }
}

impl AgentsViewMode {
  pub(super) fn open_selected(&mut self) {
    const UNAVAILABLE: &str = "Cannot open agent without an active runtime or saved session file";
    if self.anchor_selection_pending && self.options.scope.is_none() {
      self.set_status(ANCHOR_LOADING_HINT);
      return;
    }
    let Some(row) = self.rows.get(self.selected) else {
      return;
    };
    let mut status_message = None;
    let (target, ancestors) = match row.kind {
      RowKind::SubagentSummary => return self.toggle_subagent_list(self.selected),
      RowKind::Agent => (row, Vec::new()),
      RowKind::Subagent => {
        // Drill-in carries the child's ancestor chain so the tree
        // re-expands to its row on return.
        let parent = row.parent_identity.as_deref();
        let ancestors = ancestor_session_ids(&self.rows, parent);
        let target = if row.has_session_field() {
          row
        } else {
          // A child without its own runtime opens the top-level
          // ancestor, keeping the child selected on return.
          let Some(root) =
            ancestor_rows(&self.rows, parent).find(|parent| parent.kind == RowKind::Agent)
          else {
            return self.set_status(UNAVAILABLE);
          };
          self.status = None;
          status_message =
            Some("Child session is unavailable; opened its parent instead".to_string());
          root
        };
        (target, ancestors)
      }
      // A program row is read-only context: the open action never
      // fires on it.
      RowKind::Code => return,
    };
    let Some(session) = SessionTarget::from_summary(&target.summary) else {
      return self.set_status(UNAVAILABLE);
    };
    let selection = match session {
      SessionTarget::Live(active) => SessionSelection::Attach(active.to_string()),
      SessionTarget::Saved(file) => SessionSelection::Resume(PathBuf::from(file)),
    };
    let mut opened = OpenedRow::from_session(
      &self.records(),
      &target.summary,
      selection,
      ancestors,
      row.identity.clone(),
    );
    opened.status_message = status_message;
    self.opened = Some(opened);
    self.running = false;
  }

  pub(super) fn program_target(&self) -> Option<&str> {
    let row = self.rows.get(self.selected)?;
    let target = match row.kind {
      RowKind::Agent => row.identity.as_str(),
      RowKind::SubagentSummary | RowKind::Subagent => row.parent_identity.as_deref()?,
      // Unreachable (code rows are not selectable), exhaustive by
      // the match rule.
      RowKind::Code => return None,
    };
    self
      .rows
      .iter()
      .filter(|row| row.has_spawn_code)
      .find_map(|row| row.program_owner().filter(|owner| *owner == target))
  }

  pub(super) fn cycle_program_for_selected(&mut self) {
    // TS :1701-1708: no target, or a target whose children carry no
    // code, is the same report.
    let Some(target) = self.program_target().map(str::to_string) else {
      self.set_status("No program recorded for these subagents");
      return;
    };
    self.expanded_parents.insert(target.clone());
    if !self.program_shown_parents.remove(&target) {
      self.program_shown_parents.insert(target);
    }
    // `rebuild_rows` ends with TS `syncSelectedRowState`, so the
    // selection re-resolves onto its row through the rebuild.
    self.rebuild_rows();
  }

  pub(super) fn toggle_subagent_list(&mut self, index: usize) {
    let Some(target) = self.rows[index].program_owner().map(str::to_string) else {
      return;
    };
    if self.expanded_parents.remove(&target) {
      self.program_shown_parents.remove(&target);
    } else {
      self.expanded_parents.insert(target);
    }
    self.rebuild_rows();
  }

  pub(super) fn open_scope_root(&mut self, pop: bool) {
    let Some(scope) = &self.options.scope else {
      return;
    };
    self.scope_popped = pop;
    let Some(active) = scope
      .active_session_id
      .as_deref()
      .filter(|id| !id.is_empty())
      .map(str::to_string)
    else {
      // No runtime to return to: the flow reopens the view (TS
      // scope_back without a return chat continues the loop).
      self.running = false;
      return;
    };
    self.scope_back = true;
    let records = self.records();
    let expanded_ancestors = scope_ancestors(&records, scope);
    self.open_attached(&records, active, expanded_ancestors);
  }

  pub(super) fn left_return_chat(&self) -> Option<String> {
    let opened = self.opened.as_ref()?;
    self
      .options
      .return_active_session_id
      .clone()
      .filter(|left| {
        !left.is_empty()
          && !matches!(&opened.selection, SessionSelection::Attach(active) if active == left)
      })
  }

  pub(super) fn open_return_chat(&mut self) -> bool {
    let Some(active) = self
      .options
      .return_active_session_id
      .clone()
      .filter(|id| !id.is_empty())
    else {
      return false;
    };
    self.open_attached(&self.records(), active, Vec::new());
    true
  }

  fn open_attached(
    &mut self,
    records: &[UnifiedRecord],
    active: String,
    expanded_ancestors: Vec<String>,
  ) {
    let summary = records
      .iter()
      .map(crate::agents_view_state::summary_for_record)
      .find(|summary| {
        summary.get("activeSessionId").and_then(Value::as_str) == Some(active.as_str())
      })
      .unwrap_or_default();
    let mut opened = OpenedRow::from_session(
      records,
      &summary,
      SessionSelection::Attach(active),
      expanded_ancestors,
      self.selected_identity.clone().unwrap_or_default(),
    );
    opened.selected_key = self.selected_key.clone().unwrap_or_default();
    self.opened = Some(opened);
    self.running = false;
  }

  pub(super) fn refresh_incident_notices(&mut self) -> bool {
    let Some(agent_dir) = eukhe_types::platform::agent_dir() else {
      return false;
    };
    let log_path = agent_dir.join("logs").join("agent.jsonl");
    let now_ms = std::time::SystemTime::now()
      .duration_since(std::time::UNIX_EPOCH)
      .map_or(0, |duration| duration.as_millis() as i64);
    crate::incident_notices::refresh_incident_notice_state(
      &mut self.incident_notice_state,
      &log_path,
      now_ms,
    )
  }

  pub(super) fn render_incident_notice(&self, width: usize) -> Vec<Line> {
    let Some(notice) = self.incident_notice_state.notice.as_ref() else {
      return Vec::new();
    };
    let styled = self.theme.fg(
      crate::theme::ThemeColor::Warning,
      format!(
        "{} {} {}",
        crate::glyphs::WARN,
        notice.text,
        crate::incident_notices::INCIDENT_NOTICE_POINTER
      ),
    );
    // Wrap instead of truncating, so the pointer to the incident CLI
    // stays readable; `Math.max(1, width - 1)`.
    let wrap_width = width.saturating_sub(1).max(1);
    crate::width::wrap_line(&vec![styled], wrap_width)
      .into_iter()
      .map(|mut line| {
        line.insert(0, crate::Span::raw(" "));
        line
      })
      .collect()
  }
}
