//! The open flow (the entry anchor, the subagent list toggle, the
//! row-open funnel with its finish bookkeeping and the scope back/
//! root navigation) and the incident-notice surface (the structured-
//! log poll, the dismissal, and the panel render - moved with their
//! concern).
use super::{
  ancestor_session_ids, scope_ancestors, AgentsViewMode, Line, OpenedRow, PathBuf, RowKind,
  SessionSelection, Value, ANCHOR_LOADING_HINT,
};
use crate::agents_view_forest::{ancestor_rows, SessionTarget};
use crate::agents_view_state::UnifiedRecord;

impl OpenedRow {
  /// Project the opened session's metadata before restoring any different
  /// return selection (a child fallback or an attach back to the chat).
  fn from_session(
    actions: &super::action_targets::ActionTargets,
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
      has_children: actions.has_children(&selected_key),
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

  fn attached(
    records: &[UnifiedRecord],
    actions: &super::action_targets::ActionTargets,
    active: &str,
    ancestors: Vec<String>,
  ) -> Self {
    let absent = Value::Null;
    let summary = records
      .iter()
      .map(|record| &record.summary)
      .find(|summary| summary.get("activeSessionId").and_then(Value::as_str) == Some(active))
      .unwrap_or(&absent);
    Self::from_session(
      actions,
      summary,
      SessionSelection::Attach(active.to_string()),
      ancestors,
      String::new(),
    )
  }
}

impl AgentsViewMode {
  /// Feed publication derives only the two return targets, not a second
  /// copy of the roster/catalog. Selection state is applied at key time.
  pub(super) fn rebuild_return_targets(&mut self, records: &[UnifiedRecord]) {
    self.return_chat = self
      .options
      .return_active_session_id
      .as_deref()
      .filter(|active| !active.is_empty())
      .map(|active| OpenedRow::attached(records, &self.action_targets, active, Vec::new()));
    self.scope_return = self
      .options
      .scope
      .as_ref()
      .filter(|_| !self.scope_dropped)
      .and_then(|scope| {
        let active = scope
          .active_session_id
          .as_deref()
          .filter(|active| !active.is_empty())?;
        Some(OpenedRow::attached(
          records,
          &self.action_targets,
          active,
          scope_ancestors(records, scope),
        ))
      });
  }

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
      &self.action_targets,
      &target.summary,
      selection,
      ancestors,
      row.identity.clone(),
    );
    opened.status_message = status_message;
    self.opened = Some(opened);
    self.running = false;
  }

  /// The selected row's program target (TS `cycleProgramForSelected`'s
  /// target + `targetHasSpawnCode`, :1701-1735): the agent row itself
  /// for a top-level selection, its parent for a summary line or a
  /// nested child -- present only when the target's children carry a
  /// program (its summary line, or in a live tree its own row, says so).
  /// The one place that says whether the program exists: the cycle and
  /// the hint slot both read it.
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

  /// TS `cycleProgramForSelected` (:1696-1719): show or hide the spawn
  /// program of the selected row's target. The list expands with it
  /// (the code sits directly above the subagents it launched), and a
  /// target with no recorded program reports instead of toggling.
  pub(super) fn cycle_program_for_selected(&mut self) {
    // TS :1701-1708: no target, or a target whose children carry no
    // code, is the same report.
    let Some(target) = self.program_target().map(str::to_string) else {
      self.set_status("No program recorded for these subagents");
      return;
    };
    // TS :1709-1717: the program only renders inside the expanded
    // list, so reveal the expansion too, toggle the program, and
    // re-sync the selection (the rebuild can re-order rows).
    self.expanded_parents.insert(target.clone());
    if !self.program_shown_parents.remove(&target) {
      self.program_shown_parents.insert(target);
    }
    // `rebuild_rows` ends with TS `syncSelectedRowState`, so the
    // selection re-resolves onto its row through the rebuild.
    self.rebuild_rows();
  }

  /// Toggle the selected parent's subagent list (TS
  /// `toggleSubagentList`, the operator's 2026-09-28 one-line merge):
  /// alt+right and open both land here; the target is the selected
  /// row's parent for a summary line, the row itself otherwise --
  /// one line, one expansion set. An agent row with no descendants
  /// keeps the insert inert (its line never renders).
  pub(super) fn toggle_subagent_list(&mut self, index: usize) {
    let Some(target) = self.rows[index].program_owner().map(str::to_string) else {
      return;
    };
    if self.expanded_parents.remove(&target) {
      // Collapsing also hides the spawn program (TS
      // `toggleSubagentList` clears `programShownParents` with the
      // expansion, :1680-1682): the program only renders inside
      // the open list.
      self.program_shown_parents.remove(&target);
    } else {
      self.expanded_parents.insert(target);
    }
    self.rebuild_rows();
  }

  /// Hand the terminal back to the scope root's session (TS
  /// `finish({ type: "scope_back" })` when `pop`: the scoped view
  /// detaches and the flow pops the scope frame -- the return chat it
  /// opened from reopens, and a later agents-back lands in the parent
  /// scope. Escape reopens the same session without popping the frame.
  pub(super) fn open_scope_root(&mut self, pop: bool) {
    if self.options.scope.is_none() {
      return;
    }
    self.scope_popped = pop;
    let Some(opened) = self.scope_return.clone() else {
      // No runtime to return to: the flow reopens the view (TS
      // scope_back without a return chat continues the loop).
      self.running = false;
      return;
    };
    self.scope_back = true;
    self.open_attached(opened);
  }

  /// The chat this view was entered from, when the session the view
  /// opens is another one: the user left that chat for this session
  /// (`/resume`, agents-back), so the view's finish detaches it as a
  /// switch and its worker is released once idle. Escape back to the
  /// chat (or opening its row) opens the same session: nothing was left.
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

  /// Escape in the unscoped view entered from a chat (agents-back or
  /// bare `/resume`): hand the terminal back to that chat instead of
  /// exiting the app. `false` when the view has no return chat.
  pub(super) fn open_return_chat(&mut self) -> bool {
    let Some(opened) = self.return_chat.clone() else {
      return false;
    };
    self.open_attached(opened);
    true
  }

  /// Open an attach of a live session, carrying its roster depth,
  /// children, and cwd when the roster knows it.
  fn open_attached(&mut self, mut opened: OpenedRow) {
    opened.selected_row_identity = self.selected_identity.clone().unwrap_or_default();
    opened.selected_key = self.selected_key.clone().unwrap_or_default();
    self.opened = Some(opened);
    self.running = false;
  }

  /// Apply a background poll without resurrecting a notice dismissed while
  /// it ran. A changed dismissal horizon re-derives on the worker, using
  /// the newly read window rather than rereading consumed bytes.
  pub(super) fn apply_incident_refresh(
    &mut self,
    result: Result<Box<crate::incident_notices::IncidentNoticeState>, String>,
  ) -> bool {
    self.incident_refreshing = false;
    match result {
      Ok(mut state) => {
        let dismissed = &self.incident_notice_state.dismissed_horizons;
        let rederive = state.dismissed_horizons != *dismissed;
        if rederive {
          state.dismissed_horizons.clone_from(dismissed);
          state.notice.clone_from(&self.incident_notice_state.notice);
        }
        let previous = std::mem::replace(&mut self.incident_notice_state, *state);
        // The last owner of a retired log window may free thousands of
        // parsed JSON records. Retire that allocation off the UI thread.
        tokio::task::spawn_blocking(move || drop(previous));
        rederive
      }
      Err(error) => {
        self.incident_notice_state.read_error = Some(error);
        false
      }
    }
  }

  /// The incident notice lines for the header (TS `renderIncidentNotice`):
  /// the styled warning line wrapped over the pane width, each wrapped row
  /// prefixed with the one-column gutter like the startup notices.
  pub(super) fn render_incident_notice(&self, width: usize) -> Vec<Line> {
    let mut messages = Vec::new();
    if self.incident_refreshing {
      messages.push(self.theme.fg(
        crate::theme::ThemeColor::Muted,
        "Checking daemon incidents...",
      ));
    }
    if let Some(error) = &self.incident_notice_state.read_error {
      messages.push(self.theme.fg(
        crate::theme::ThemeColor::Warning,
        format!("Incident log unavailable: {error}"),
      ));
    }
    if let Some(notice) = &self.incident_notice_state.notice {
      messages.push(self.theme.fg(
        crate::theme::ThemeColor::Warning,
        format!(
          "{} {} {}",
          crate::glyphs::WARN,
          notice.text,
          crate::incident_notices::INCIDENT_NOTICE_POINTER
        ),
      ));
    }
    // Wrap instead of truncating, so the pointer to the incident CLI
    // stays readable; `Math.max(1, width - 1)`.
    let wrap_width = width.saturating_sub(1).max(1);
    messages
      .into_iter()
      .flat_map(|styled| crate::width::wrap_line(&vec![styled], wrap_width))
      .map(|mut line| {
        line.insert(0, crate::Span::raw(" "));
        line
      })
      .collect()
  }
}

/// The UI only snapshots shared entries and small display metadata. File
/// reads, parsing, sorting and incident classification run on the blocking
/// pool; this run's sender cannot publish into a later view.
pub(super) fn spawn_incident_refresh(
  mode: &mut AgentsViewMode,
  tx: tokio::sync::mpsc::UnboundedSender<super::UiInput>,
) {
  mode.incident_refreshing = true;
  let mut state = mode.incident_notice_state.clone();
  tokio::spawn(async move {
    let failed = tx.clone();
    let result = tokio::task::spawn_blocking(move || {
      if let Some(agent_dir) = eukhe_types::platform::agent_dir() {
        let log_path = agent_dir.join("logs").join("agent.jsonl");
        let now_ms = std::time::SystemTime::now()
          .duration_since(std::time::UNIX_EPOCH)
          .map_or(0, |duration| duration.as_millis() as i64);
        crate::incident_notices::refresh_incident_notice_state(&mut state, &log_path, now_ms);
      }
      // If the view left, the failed send also frees this snapshot on
      // the blocking pool rather than on a shared async worker.
      let _ = tx.send(super::UiInput::IncidentsLoaded(Ok(Box::new(state))));
    })
    .await;
    if let Err(error) = result {
      let _ = failed.send(super::UiInput::IncidentsLoaded(Err(error.to_string())));
    }
  });
}
