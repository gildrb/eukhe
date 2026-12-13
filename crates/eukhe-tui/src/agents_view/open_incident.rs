//! The open flow (the entry anchor, the subagent list toggle, the
//! row-open funnel with its finish bookkeeping and the scope back/
//! root navigation) and the incident-notice surface (the structured-
//! log poll, the dismissal, and the panel render - moved with their
//! concern).
use super::{
    ancestor_session_ids, has_session_children, scope_ancestors, AgentsViewMode, Line, OpenedRow,
    PathBuf, RowKind, SessionSelection, Value, ANCHOR_LOADING_HINT,
};
use crate::agents_view_forest::{ancestor_rows, SessionTarget};
use crate::agents_view_state::UnifiedRecord;

impl OpenedRow {
    /// Project the opened session's metadata before restoring any different
    /// return selection (a child fallback or an attach back to the chat).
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
        const UNAVAILABLE: &str =
            "Cannot open agent without an active runtime or saved session file";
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
                    let Some(root) = ancestor_rows(&self.rows, parent)
                        .find(|parent| parent.kind == RowKind::Agent)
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
        self.rows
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

    /// The chat this view was entered from, when the session the view
    /// opens is another one: the user left that chat for this session
    /// (`/resume`, agents-back), so the view's finish detaches it as a
    /// switch and its worker is released once idle. Escape back to the
    /// chat (or opening its row) opens the same session: nothing was left.
    pub(super) fn left_return_chat(&self) -> Option<String> {
        let opened = self.opened.as_ref()?;
        self.options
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

    /// Open an attach of a live session, carrying its roster depth,
    /// children, and cwd when the roster knows it.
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

    /// TS `refreshIncidentNotices`: one best-effort poll of the structured
    /// agent log (a missing or unreadable log simply retries a bounded
    /// tail on the next poll and never breaks the view). `true` when the
    /// collapsed notice line changed, so the caller re-renders.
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

    /// Dismiss the collapsed incident notice (TS `dismissIncidentNotice`):
    /// `false` when none is showing; the dismissal status line confirms it.
    pub(super) fn dismiss_incident_notice(&mut self) -> bool {
        if !crate::incident_notices::dismiss_incident_notice_state(&mut self.incident_notice_state)
        {
            return false;
        }
        self.set_status("Incident notice dismissed");
        true
    }

    /// The incident notice lines for the header (TS `renderIncidentNotice`):
    /// the styled warning line wrapped over the pane width, each wrapped row
    /// prefixed with the one-column gutter like the startup notices.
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
