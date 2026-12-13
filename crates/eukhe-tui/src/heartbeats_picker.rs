//! The `/heartbeats` management view (TS `HeartbeatManagerComponent`,
//! redesigned per the operator's 2026-09-23 directive): the current
//! session's heartbeats as a columned table (interval, label, next run,
//! status) instead of text blobs, and Enter on a row opens the detail
//! drill-in -- the full prompt text, which agent created it, and the
//! management actions (pause/resume, stop) as up/down-selectable rows in
//! the same control pattern as the `/mcp` view. The table fills the full
//! width of the TUI (the operator's 2026-09-24 ruling): the selected
//! row's wash spans the terminal width while the columns keep their
//! content-hug geometry. Rendered inline-picker style (the `/model`
//! geometry -- a plain-text title line with the status counts, the
//! shortcuts at the bottom with no rule below them, one blank line of
//! spacing under the hint).

use serde_json::Value;

use crate::config_selector::{list_window, selection_step};
use crate::keybindings::{format_key_text, KeybindingsManager};
use crate::menu_panel::{
    action_row, fill_row, menu_list_layout, pane_footer, pane_header_lines, plain_cell, status_dot,
};
use crate::theme::{Theme, ThemeColor};
use crate::width::{str_width, truncate_line, wrap_text};
use crate::{Line, Span};

mod data;

pub use data::{
    default_heartbeat_name, format_timestamp, next_run_label, parse_heartbeat_job,
    parse_heartbeats, scope_heartbeats, session_label, single_line, sort_heartbeats, source_label,
    DeliveryMode, HeartbeatEntry, HeartbeatJob, JobSource, JobStatus,
};

mod schedule;

pub use schedule::human_schedule;

mod render;

use render::{detail_block_lines, detail_pairs, Columns};

/// The preferred visible rows of the list (TS
/// `PREFERRED_VISIBLE_HEARTBEATS`).
const PREFERRED_VISIBLE: usize = 8;

/// Rows the list reserves outside its items (the inline geometry: rule,
/// title, blank, column header, blank, hint, blank -- the shortcuts ride
/// the pane's last row with no rule below them, one blank line of
/// spacing under them instead (the operator's 2026-09-24 /model ruling);
/// the conditional scroll-indicator row rides `menu_list_layout`'s
/// scroll reservation, never counted twice).
const LIST_FRAME_ROWS: usize = 7;

/// The detail pane's labeled-pair row budget: the seven base pairs
/// (created, session, delivery, schedule, next run, runs, last error)
/// all fit -- the schedule fact (item 3) must never displace the error
/// row to the clipped tail.
const MAX_DETAIL_ROWS: usize = 7;

/// One status toggle, then stop.
const ACTION_COUNT: usize = 2;

/// The management-action vocabulary (TS `AgentHeartbeatManagementAction`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HeartbeatAction {
    Pause,
    Resume,
    Stop,
}

impl HeartbeatAction {
    /// The wire word (TS `heartbeat_manage` action values).
    #[must_use]
    pub fn as_wire(self) -> &'static str {
        match self {
            HeartbeatAction::Pause => "pause",
            HeartbeatAction::Resume => "resume",
            HeartbeatAction::Stop => "stop",
        }
    }
}

/// The pane's interactive mode: the columned list, or the selected
/// heartbeat's detail drill-in (TS `HeartbeatManagerMode`, redesigned).
#[derive(Debug, Clone, PartialEq, Eq)]
enum Mode {
    List,
    /// The selected heartbeat's detail drill-in: the full prompt text,
    /// the created-by facts, and the action rows (`action_index` in
    /// their selection).
    Detail {
        action_index: usize,
    },
}

/// One key press while the view is open.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HeartbeatsPickerAction {
    /// Esc / Ctrl+C / back on the list: close without acting.
    Close,
    /// Enter on an action row: the caller runs the management request.
    Manage {
        active_session_id: String,
        job_id: String,
        action: HeartbeatAction,
    },
    /// Navigation only.
    None,
}

/// The `/heartbeats` management view.
#[derive(Debug)]
pub struct HeartbeatsPicker {
    /// The scoped, sorted catalog.
    heartbeats: Vec<HeartbeatEntry>,
    /// The selected heartbeat's job id (TS `selectedHeartbeatId`).
    selected_heartbeat_id: Option<String>,
    mode: Mode,
    /// The last catalog fetch failure (TS `heartbeatCatalogFetchError`).
    fetch_error: Option<String>,
    /// The last management-action error (TS `error`).
    error: Option<String>,
    viewport_rows: usize,
}

impl HeartbeatsPicker {
    /// Build the view over a fetched (scoped, sorted) catalog.
    #[must_use]
    pub fn new(
        heartbeats: Vec<HeartbeatEntry>,
        fetch_error: Option<String>,
        preselect: Option<String>,
        viewport_rows: usize,
    ) -> Self {
        let mut picker = HeartbeatsPicker {
            heartbeats,
            selected_heartbeat_id: preselect,
            mode: Mode::List,
            fetch_error,
            error: None,
            viewport_rows,
        };
        // A carried selection (the dock's chosen row) survives the
        // open; anything else lands on the first row (TS default).
        picker.conform_selection();
        picker
    }

    /// A landed catalog refresh (TS `applyHeartbeatCatalog`): replace the
    /// rows, clear the fetch error, and keep the selection when the job
    /// survived.
    pub fn apply_catalog(&mut self, heartbeats: Vec<HeartbeatEntry>, fetch_error: Option<String>) {
        self.heartbeats = heartbeats;
        self.fetch_error = fetch_error;
        self.conform_selection();
    }

    /// A management result (TS `manageHeartbeat`'s catalog patch): a stop
    /// removes the row, anything else replaces the job in place; the pane
    /// returns to the list.
    pub fn apply_managed_job(&mut self, updated: HeartbeatJob, stopped: bool) {
        if stopped {
            self.heartbeats.retain(|entry| entry.job.id != updated.id);
        } else if let Some(entry) = self
            .heartbeats
            .iter_mut()
            .find(|entry| entry.job.id == updated.id)
        {
            entry.job = updated;
        }
        self.conform_selection();
        self.back_to_list();
    }

    /// Surface a management-action failure (TS `runAction`'s catch).
    pub fn set_action_error(&mut self, error: String) {
        self.error = Some(error);
        self.mode = Mode::List;
    }

    /// Surface a background-catalog refresh failure (TS
    /// `heartbeatCatalogFetchError`): the rows stay (stale-while-revalidate)
    /// and the failure renders inside the view until the next good refresh.
    pub fn set_fetch_error(&mut self, error: Option<String>) {
        self.fetch_error = error;
    }

    /// Return to the list pane without a job patch (TS `runAction`'s
    /// success path still ends in `{ type: "list" }`).
    pub fn back_to_list(&mut self) {
        self.mode = Mode::List;
        self.error = None;
    }

    /// Reset the selection to the first row when the selected job vanished
    /// (TS `render`'s fallback).
    fn conform_selection(&mut self) {
        // A detail pane always belongs to the selected job. If it vanishes
        // on refresh, go back to the list without clearing any error.
        if self.selected_index().is_none() {
            self.selected_heartbeat_id = self.heartbeats.first().map(|entry| entry.job.id.clone());
            self.mode = Mode::List;
        }
    }

    /// Resolve the selection by id. Duplicate ids select their first row.
    fn selected_index(&self) -> Option<usize> {
        let id = self.selected_heartbeat_id.as_deref()?;
        self.heartbeats.iter().position(|entry| entry.job.id == id)
    }

    /// The action rows of one heartbeat (TS `availableActions`): the
    /// pause/resume complement of its status, then stop.
    fn available_actions(
        entry: &HeartbeatEntry,
    ) -> [(&'static str, HeartbeatAction, &'static str); ACTION_COUNT] {
        let toggle = if entry.job.is_active() {
            (
                "Pause heartbeat",
                HeartbeatAction::Pause,
                "Stop deliveries until resumed",
            )
        } else {
            (
                "Resume heartbeat",
                HeartbeatAction::Resume,
                "Continue scheduled deliveries",
            )
        };
        [
            toggle,
            (
                "Stop heartbeat",
                HeartbeatAction::Stop,
                "Permanently remove this heartbeat",
            ),
        ]
    }

    /// One key id (TS `handleInput`, minus the busy gate: the session UI
    /// awaits the management request itself).
    pub fn handle_key(&mut self, key: &str, kb: &KeybindingsManager) -> HeartbeatsPickerAction {
        // Cancel keys close the view (TS `tui.select.cancel`).
        if key == "ctrl+c" || kb.matches(key, "tui.select.cancel") {
            return HeartbeatsPickerAction::Close;
        }
        // Back (left): the detail pane returns to the list, the list closes.
        if kb.matches(key, "app.modal.back") {
            if self.mode == Mode::List {
                return HeartbeatsPickerAction::Close;
            }
            self.back_to_list();
            return HeartbeatsPickerAction::None;
        }
        if let Some(delta) = selection_step(kb, key) {
            self.move_selection(delta);
            return HeartbeatsPickerAction::None;
        }
        // The open-selected binding (right) opens the selected heartbeat's
        // detail drill-in from the list.
        if (self.mode == Mode::List && kb.matches(key, "app.heartbeats.openSelected"))
            || kb.matches(key, "tui.select.confirm")
        {
            return self.confirm_selection();
        }
        HeartbeatsPickerAction::None
    }

    /// Move the selection (TS `moveSelection`): the list walks rows by job
    /// id, the detail pane walks its action rows by index.
    fn move_selection(&mut self, delta: isize) {
        let next = |index: usize, count: usize| {
            index
                .saturating_add_signed(delta)
                .min(count.saturating_sub(1))
        };
        match &mut self.mode {
            Mode::List => {
                let index = next(self.selected_index().unwrap_or(0), self.heartbeats.len());
                self.selected_heartbeat_id =
                    self.heartbeats.get(index).map(|entry| entry.job.id.clone());
            }
            Mode::Detail { action_index } => *action_index = next(*action_index, ACTION_COUNT),
        }
    }

    /// Enter on the list opens the selected heartbeat's detail drill-in;
    /// Enter on an action row runs it (TS `confirmSelection`).
    fn confirm_selection(&mut self) -> HeartbeatsPickerAction {
        let Mode::Detail { action_index } = self.mode else {
            if self.selected_heartbeat_id.is_some() {
                self.mode = Mode::Detail { action_index: 0 };
            }
            return HeartbeatsPickerAction::None;
        };
        let entry = self.detail_entry();
        let (_, action, _) = Self::available_actions(entry)[action_index];
        HeartbeatsPickerAction::Manage {
            active_session_id: entry.job.active_session_id.clone(),
            job_id: entry.job.id.clone(),
            action,
        }
    }

    /// Detail opens only on a selected row. Every catalog mutation
    /// conforms the selection before another key or render can observe it.
    fn detail_entry(&self) -> &HeartbeatEntry {
        &self.heartbeats[self
            .selected_index()
            .expect("detail has a selected heartbeat")]
    }

    /// Fetch and management errors each add a blank and a message to the footer.
    fn error_rows(&self) -> usize {
        2 * (usize::from(self.fetch_error.is_some()) + usize::from(self.error.is_some()))
    }

    /// The list's visible-row budget (TS `getListLayout`, inline shape).
    fn visible_items(&self) -> usize {
        let reserved = LIST_FRAME_ROWS + self.error_rows();
        // The shared layout floors at one row so a picker never reads
        // empty; this view must never render past its viewport, so a
        // frame too short for any row renders none (the scroll
        // indicator follows: nothing to scroll).
        if self.viewport_rows <= reserved {
            return 0;
        }
        menu_list_layout(
            Some(self.viewport_rows),
            PREFERRED_VISIBLE,
            self.heartbeats.len(),
            reserved,
            1,
        )
    }

    /// Render the view's frame: the columned list or the detail drill-in.
    #[must_use]
    pub fn render(&self, theme: &Theme, width: usize, kb: &KeybindingsManager) -> Vec<Line> {
        let (body, hint) = match self.mode {
            Mode::List => (self.render_list(theme, width), Self::list_hint(kb)),
            Mode::Detail { action_index } => (
                self.render_detail(theme, width, action_index),
                Self::detail_hint(kb),
            ),
        };
        let mut lines = self.finish_pane(body, theme, width, &hint);
        // The budget math keeps every normal viewport exact; a terminal
        // shorter than the frame itself degrades by truncation -- the
        // pane never renders past its allocated rows.
        lines.truncate(self.viewport_rows.max(1));
        lines
    }

    /// The list pane (the `/model` picker idiom over a columned table):
    /// the title line with the status counts, the dim column header, one
    /// row per heartbeat, the scroll indicator, and a single bottom hint
    /// line.
    fn render_list(&self, theme: &Theme, width: usize) -> Vec<Line> {
        let counts: Vec<(ThemeColor, String)> = self.status_counts();
        let mut lines = pane_header_lines(theme, width, "Heartbeats", &counts, None);
        if let Some(selected) = self.selected_index() {
            let columns = Columns::new(width, &self.heartbeats);
            lines.push(columns.header_row(theme, width));
            let visible = self.visible_items();
            let (start, end) = list_window(selected, self.heartbeats.len(), visible);
            let now = crate::agents_view_state::now_ms();
            for (index, entry) in self.heartbeats[start..end].iter().enumerate() {
                let is_selected = start + index == selected;
                lines.push(columns.entry_row(theme, width, entry, is_selected, now));
            }
            if visible > 0 && visible < self.heartbeats.len() {
                lines.push(vec![
                    Span::raw("  "),
                    theme.fg_span(
                        ThemeColor::Muted,
                        format!("({}/{})", selected + 1, self.heartbeats.len()),
                    ),
                ]);
            }
        } else {
            lines.push(vec![
                Span::raw("  "),
                theme.fg_span(ThemeColor::Muted, "No running or paused heartbeats"),
            ]);
        }
        lines
    }

    /// The active/paused counts for the title line's right-aligned
    /// cluster (TS `countLabel`'s numbers, in the status colors).
    fn status_counts(&self) -> Vec<(ThemeColor, String)> {
        let active = self
            .heartbeats
            .iter()
            .filter(|entry| entry.job.is_active())
            .count();
        let paused = self.heartbeats.len() - active;
        let mut counts = Vec::new();
        if active > 0 {
            counts.push((ThemeColor::Success, format!("{active} active")));
        }
        if paused > 0 {
            counts.push((ThemeColor::Warning, format!("{paused} paused")));
        }
        counts
    }

    /// The detail drill-in: the heartbeat's name and schedule, the full
    /// prompt text (wrapped, never single-lined), the created-by facts,
    /// and the action rows in the `/mcp` view's control pattern.
    fn render_detail(&self, theme: &Theme, width: usize, action_index: usize) -> Vec<Line> {
        let entry = self.detail_entry();
        let name = entry
            .job
            .display_label()
            .unwrap_or_else(|| default_heartbeat_name(entry));
        let schedule = human_schedule(&entry.job.schedule_expression);
        let subtitle = format!("{schedule} - {}", entry.job.status);
        let mut lines = pane_header_lines(theme, width, name, &[], Some(&subtitle));
        let actions = Self::available_actions(entry);
        let pairs = detail_pairs(entry, schedule, crate::agents_view_state::now_ms());
        // The pane's fixed rows: the header block (rule, title, subtitle,
        // blank), the blank before the actions, the action rows, the
        // footer (blank, hint, blank), and the error rows when present.
        let fixed = 4 + 1 + actions.len() + 3 + self.error_rows();
        // The created-by pairs shrink first (they summarize; the full
        // prompt text is the drill-in's content), then the prompt clips
        // its tail -- the action rows never yield. The prompt block's own
        // leading blank and label ride the budget too, and the pairs
        // block's blank renders only with its rows.
        // The prompt is the drill-in's content: when the default math
        // starves it, the pairs shrink first (they summarize -- the
        // documented order) until at least one prompt row renders. A
        // heartbeat without prompt text never trades pairs away.
        let has_prompt = !entry.job.prompt.trim().is_empty();
        let mut pairs_rows = pairs.len().min(MAX_DETAIL_ROWS);
        if has_prompt {
            pairs_rows = pairs_rows.min(self.viewport_rows.saturating_sub(fixed + 4));
        }
        let prompt_budget = self
            .viewport_rows
            .saturating_sub(fixed + 1 + pairs_rows + 2);
        if prompt_budget > 0 && has_prompt {
            let prompt_width = width.saturating_sub(4).max(10);
            let prompt = crate::menu_panel::scrub_controls(&entry.job.prompt);
            let wrapped = wrap_text(&prompt, prompt_width);
            lines.push(Vec::new());
            lines.push(vec![
                Span::raw("  "),
                theme.fg_span(ThemeColor::Dim, "Prompt".to_string()),
            ]);
            let clipped = wrapped.len() > prompt_budget && prompt_budget > 1;
            let shown = prompt_budget - usize::from(clipped);
            for line in wrapped.iter().take(shown) {
                let mut row = vec![Span::raw("  ")];
                row.extend(line.iter().cloned());
                lines.push(truncate_line(&row, width, ""));
            }
            if clipped {
                lines.push(vec![
                    Span::raw("  "),
                    theme.fg_span(ThemeColor::Dim, crate::glyphs::ELLIPSIS.to_string()),
                ]);
            }
        }
        if pairs_rows > 0 {
            lines.push(Vec::new());
            lines.extend(detail_block_lines(theme, width, &pairs[..pairs_rows]));
        }
        lines.push(Vec::new());
        for (index, (label, _, description)) in actions.iter().enumerate() {
            lines.push(action_row(
                theme,
                width,
                label,
                description,
                index == action_index,
            ));
        }
        lines
    }

    /// The list's bottom hint line: every shortcut in one line (the close
    /// key never repeats). The open and close segments carry both of
    /// their keys while both are bound -- the confirm/openSelected pair
    /// opens the detail drill-in, the back/cancel pair closes from the
    /// list -- and an override that empties one of the pair drops that
    /// key (the hint never advertises a key the handler does not take;
    /// the confirm/cancel fallbacks are the pane's core keys).
    fn list_hint(kb: &KeybindingsManager) -> String {
        let key = |binding: &str, fallback: &str| {
            kb.first_key(binding)
                .map_or_else(|| fallback.to_string(), |key| format_key_text(&key))
        };
        let bound = |binding: &str| kb.first_key(binding).map(|key| format_key_text(&key));
        let mut open = key("tui.select.confirm", "Enter");
        if let Some(detail) = bound("app.heartbeats.openSelected") {
            open.push('/');
            open.push_str(&detail);
        }
        let mut close = key("tui.select.cancel", "Esc");
        if let Some(back) = bound("app.modal.back") {
            close = format!("{back}/{close}");
        }
        format!(
            "{}/{} move - {open} open - {close} close",
            key("tui.select.up", crate::glyphs::KEY_UP),
            key("tui.select.down", crate::glyphs::KEY_DOWN),
        )
    }

    /// The detail pane's bottom hint line.
    fn detail_hint(kb: &KeybindingsManager) -> String {
        let key = |binding: &str, fallback: &str| {
            kb.first_key(binding)
                .map_or_else(|| fallback.to_string(), |key| format_key_text(&key))
        };
        format!(
            "{}/{} move - {} run - {} back - {} close",
            key("tui.select.up", crate::glyphs::KEY_UP),
            key("tui.select.down", crate::glyphs::KEY_DOWN),
            key("tui.select.confirm", "Enter"),
            key("app.modal.back", crate::glyphs::KEY_LEFT),
            key("tui.select.cancel", "Esc"),
        )
    }

    fn finish_pane(
        &self,
        mut lines: Vec<Line>,
        theme: &Theme,
        width: usize,
        hint: &str,
    ) -> Vec<Line> {
        if let Some(fetch_error) = &self.fetch_error {
            lines.push(Vec::new());
            let line = vec![
                Span::raw("  "),
                theme.fg_span(
                    ThemeColor::Warning,
                    format!("Heartbeat refresh failed: {}", single_line(fetch_error)),
                ),
            ];
            lines.push(truncate_line(&line, width, ""));
        }
        pane_footer(lines, theme, width, self.error.as_deref(), hint)
    }
}

#[cfg(test)]
mod tests;
