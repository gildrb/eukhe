//! The dedicated bash view (the operator's 2026-09-23 redesign, refined
//! 2026-09-24): the session's kernel bash registry -- the background
//! commands the agent's REPL started -- as a columned table (command,
//! duration, pid, status) whose columns hug their content (the columns
//! never stretch to the terminal edge) while the table surface fills
//! the full width (the selected row's wash spans the terminal, the
//! operator's 2026-09-24 ruling), and Enter on a row opens the detail
//! drill-in (the operator's refined shape): one metadata row (pid,
//! started, duration, status), the exact command, and the fetched output
//! tail in a scrollable region -- up/down walk the output, and reaching
//! the top of the loaded window lazily loads more of the tail (the
//! window starts at [`FIRST_TAIL_LINES`] and doubles on each load up to
//! the 200-line wire cap). The status colors code the rows (running
//! green, finished dim, failed red). The pane runs all the way to the
//! bottom of the screen: no rule rides below the shortcuts hint -- one
//! blank line of spacing rides under it (the operator's 2026-09-24
//! ruling). Pure
//! presentation and selection: the host owns the 2s registry refresh,
//! fetches the output tails, and executes the kill.

use serde_json::Value;

use crate::keybindings::{format_key_text, KeybindingsManager};
use crate::menu_panel::{
    action_row, fill_row, menu_list_layout, pane_footer, pane_header_lines, plain_cell,
    scrub_controls, status_dot,
};
use crate::theme::{Theme, ThemeColor};
use crate::width::{str_width, truncate_line, wrap_text};
use crate::{Line, Span};

mod render;

#[cfg(test)]
use render::format_duration;
use render::{marker_line, metadata_row, Columns};

/// The preferred visible rows of the list.
const PREFERRED_VISIBLE: usize = 8;

/// Rows the list reserves outside its items (the inline geometry: rule,
/// title, blank, column header, blank, hint, blank -- the conditional
/// scroll-indicator row rides `menu_list_layout`'s scroll reservation,
/// never counted twice). No rule rides below the hint: one blank line of
/// spacing rides under the shortcuts instead (the operator's 2026-09-24
/// ruling).
const LIST_FRAME_ROWS: usize = 7;

/// The lines the open detail asks for first (the lazy tail: the pane
/// shows the newest output and loads more of it on upward scroll, so a
/// finished task's full output never loads up front).
pub const FIRST_TAIL_LINES: u32 = 50;

/// The lines the host's `tail_kernel_bash` request can carry at most (the
/// wire's own cap, a u32 on the payload): the load-more window doubles up
/// to this and stops.
pub const TAIL_LINES: u32 = 200;

/// An opaque kernel bash id and its latest catalog metadata (the
/// `list_kernel_bash` wire rows).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BashActivity {
    pub id: String,
    pub command: String,
    pub pid: Option<u32>,
    pub started_at: Option<String>,
    pub status: BashStatus,
    pub exit_code: Option<i64>,
    pub duration_ms: Option<u64>,
}

/// A kernel bash's status: `running`, or the registry's other word as
/// sent (scrubbed; `unknown` when absent).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BashStatus {
    Running,
    Other(String),
}

impl BashStatus {
    /// Parse the wire word.
    #[must_use]
    pub fn parse(status: String) -> Self {
        match status.as_str() {
            "running" => Self::Running,
            _ => Self::Other(status),
        }
    }

    /// The wire word.
    #[must_use]
    pub fn as_str(&self) -> &str {
        match self {
            Self::Running => "running",
            Self::Other(status) => status,
        }
    }
}

impl std::fmt::Display for BashStatus {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

impl BashActivity {
    pub(crate) fn running(&self) -> bool {
        self.status == BashStatus::Running
    }
}

/// Accept either the daemon response's `activities` array or the array
/// itself. Rows without a nonempty string id are ignored; ids are never
/// interpreted as pids. Running shells ride the top (the operator's
/// running-first ruling, 2026-09-25): the stable sort keeps the
/// registry's own order within each side, the idle, stopped, and dead
/// rows follow the live work.
#[must_use]
pub fn parse_bash_activities(data: &Value) -> Vec<BashActivity> {
    let rows = data.get("activities").unwrap_or(data);
    let mut activities: Vec<BashActivity> = rows
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|row| {
            let id = row.get("id")?.as_str()?.trim();
            if id.is_empty() {
                return None;
            }
            Some(BashActivity {
                id: id.to_string(),
                // Every process-supplied string renders somewhere in the
                // view: control characters scrub at the parse boundary.
                command: row
                    .get("command")
                    .and_then(Value::as_str)
                    .map_or_default(scrub_controls),
                pid: row
                    .get("pid")
                    .and_then(Value::as_u64)
                    .and_then(|pid| pid.try_into().ok()),
                started_at: row
                    .get("startedAt")
                    .and_then(Value::as_str)
                    .map(scrub_controls),
                status: BashStatus::parse(scrub_controls(
                    row.get("status")
                        .and_then(Value::as_str)
                        .unwrap_or("unknown"),
                )),
                exit_code: row.get("exitCode").and_then(Value::as_i64),
                duration_ms: row.get("durationMs").and_then(Value::as_u64),
            })
        })
        .collect();
    activities.sort_by_key(|activity| !activity.running());
    activities
}

/// The pane's interactive mode: the columned list, or a row's detail
/// drill-in.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Mode {
    List,
    Detail,
}

/// One key press while the view is open.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BashViewAction {
    Close,
    /// Enter on a list row: the host fetches the row's output tail
    /// ([`FIRST_TAIL_LINES`] lines) and delivers it back with
    /// [`BashView::set_output`]; `generation` stamps the open it was
    /// issued under.
    OpenDetail {
        id: String,
        generation: u64,
    },
    /// Up at the top of the loaded output window (the lazy tail): the
    /// host re-fetches the row's output with the grown `lines` window
    /// and delivers it back the same way, stamped with the same open's
    /// `generation`.
    LoadMore {
        id: String,
        generation: u64,
        lines: u32,
    },
    /// Enter in the detail on the cancel action: the host runs
    /// `kill_kernel_bash` and refreshes the registry.
    Kill {
        id: String,
    },
    None,
}

/// The dedicated bash view over the kernel bash registry.
#[derive(Debug)]
pub struct BashView {
    /// The latest registry snapshot (the host's 2s refresh keeps it
    /// current).
    activities: Vec<BashActivity>,
    /// The detail drill-in's open generation: each open increments it,
    /// and the host stamps its tail requests with the generation they
    /// were issued under -- a late response from an earlier open of the
    /// same row never overwrites the newer one's output.
    detail_generation: u64,
    /// First row with the selected id, or zero in an empty list. A detail
    /// always names this row: only list navigation changes the selection,
    /// and a refresh that loses the id closes the detail.
    selected: usize,
    mode: Mode,
    /// The fetched output window of the open detail row: `Some` once a
    /// tail landed (empty output included), `None` while the open fetch
    /// is in flight.
    output_tail: Option<Vec<String>>,
    /// The tail window the current detail open holds: it starts at
    /// [`FIRST_TAIL_LINES`] and each lazy load doubles it up to
    /// [`TAIL_LINES`].
    tail_window: u32,
    /// The loaded window holds everything the wire can still give: set
    /// when a response came back shorter than its request (the kernel
    /// retained buffer's own end) or the wire's line cap was reached.
    /// Upward scroll at the top then shows the leading marker instead of
    /// issuing another fetch.
    tail_complete: bool,
    /// A lazy load-more fetch is in flight: the marker stays and the up
    /// key does not stack a second request.
    loading_more: bool,
    /// The failed open fetch's retry is in flight (an Up press re-issued
    /// it): further Ups do not stack duplicates, and the retry's landing
    /// or failure clears the claim -- a late duplicate failure can never
    /// paint an error over output that already arrived.
    open_retry: bool,
    /// The output region's scroll position: how many lines the window
    /// rides lifted off the newest output (0 = bottom-anchored on the
    /// newest lines).
    scroll_from_end: usize,
    /// The output region's rendered height from the last paint: the key
    /// loop's scroll math walks the same window the pane rendered (a
    /// render always precedes a key press; 0 means nothing painted yet
    /// and the region cannot scroll).
    detail_region_rows: std::cell::Cell<usize>,
    error: Option<String>,
    /// Whether the shown error came from a tail fetch: a later
    /// successful fetch supersedes it (the retried load proves the
    /// failure gone); a kill error keeps the registry-refresh lifecycle
    /// ([`BashView::clear_error`]).
    fetch_error: bool,
    viewport_rows: usize,
}

impl BashView {
    /// Build the view over a registry snapshot.
    #[must_use]
    pub fn new(activities: Vec<BashActivity>, viewport_rows: usize) -> Self {
        Self {
            activities,
            detail_generation: 0,
            selected: 0,
            mode: Mode::List,
            output_tail: None,
            tail_window: FIRST_TAIL_LINES,
            tail_complete: false,
            loading_more: false,
            open_retry: false,
            scroll_from_end: 0,
            detail_region_rows: std::cell::Cell::new(0),
            error: None,
            fetch_error: false,
            viewport_rows,
        }
    }

    /// Reset the open detail's fetched-output state (new open, back to
    /// the list, or the row vanished): the next open starts from a fresh
    /// [`FIRST_TAIL_LINES`] window, bottom-anchored, with nothing in
    /// flight.
    fn reset_detail_output(&mut self) {
        self.output_tail = None;
        self.tail_window = FIRST_TAIL_LINES;
        self.tail_complete = false;
        self.loading_more = false;
        self.open_retry = false;
        self.scroll_from_end = 0;
    }

    /// A landed registry refresh: replace the rows, keep the selection on
    /// the surviving id, and drop a detail pane whose row vanished.
    pub fn apply_activities(&mut self, activities: Vec<BashActivity>) {
        let selected = self
            .activities
            .get(self.selected)
            .and_then(|current| activities.iter().position(|row| row.id == current.id));
        self.activities = activities;
        self.selected = selected.unwrap_or_default();
        if selected.is_none() {
            self.mode = Mode::List;
            self.reset_detail_output();
        }
    }

    /// A fetched output window of one row (the host's `tail_kernel_bash`
    /// response); a window for a closed pane, a different row, or an
    /// earlier open of the same row is ignored. The open fetch
    /// bottom-anchors the region; a lazy load-more's larger window keeps
    /// the scroll anchored so the region continues into the newly loaded
    /// older lines, and a window that grew nothing keeps the current one
    /// (the retained buffer's end -- or the wire's byte cap -- was
    /// reached).
    pub fn set_output(&mut self, id: &str, tail: &str, generation: u64) {
        if self.mode != Mode::Detail
            || self.activities[self.selected].id != id
            || self.detail_generation != generation
        {
            return;
        }
        // Keep every fetched line inert while preserving the kernel's
        // leading and trailing spacing (indented logs and fixed-width rows).
        let lines: Vec<String> = tail.lines().map(scrub_controls).collect();
        // A landed window supersedes a shown fetch error (the retry -- or
        // the fresh open -- proves the failure gone); a kill error keeps
        // its registry-refresh lifecycle. A landed window also releases
        // the open retry's in-flight claim.
        self.open_retry = false;
        if self.fetch_error {
            self.clear_error();
        }
        if self.loading_more {
            self.loading_more = false;
            if let Some(output) = self
                .output_tail
                .as_mut()
                .filter(|output| lines.len() > output.len())
            {
                // The region keeps walking into the newly loaded lines:
                // the user pressed up at the loaded top, so the window
                // lands anchored just above where it stopped (measured
                // from the end, one old window's height back).
                self.scroll_from_end = output.len();
                *output = lines;
            }
        } else {
            self.scroll_from_end = 0;
            self.output_tail = Some(lines);
        }
        let loaded = self.output_tail.as_ref().map_or(0, Vec::len);
        self.tail_complete = loaded < self.tail_window as usize || self.tail_window >= TAIL_LINES;
    }

    pub(crate) fn detail_id(&self) -> Option<String> {
        (self.mode == Mode::Detail).then(|| self.activities[self.selected].id.clone())
    }

    /// Surface a fetch or kill failure (the host's error channel). A
    /// fetch failure carries the detail-open generation it was issued
    /// under -- like the tail responses, a late error from an earlier
    /// open of the same row never lands on the newer open (and never
    /// releases its in-flight load claim). A landed fetch failure
    /// restores the lazy-load window to the loaded size (so the retry
    /// re-issues instead of reading the wire cap as the end) and
    /// releases the in-flight claim for the retry; a kill error touches
    /// neither -- it knows nothing about the load's fate.
    pub fn set_error(&mut self, error: String, fetch: bool, generation: Option<u64>) {
        if fetch {
            if generation.is_some_and(|generation| generation != self.detail_generation) {
                return;
            }
            // A failed lazy load never leaves its grown window behind:
            // the retry re-issues from the loaded size (a window left at
            // the wire's line cap would read as the end and stop
            // retrying -- the remaining output would be permanently
            // inaccessible).
            if self.loading_more {
                self.tail_window = self
                    .output_tail
                    .as_ref()
                    .map_or(FIRST_TAIL_LINES, |output| output.len() as u32);
            }
            // Only a fetch failure releases the in-flight claims (the
            // lazy load's, the open retry's): a kill error knows nothing
            // about the fetches' fate, and a duplicate racing the still-
            // in-flight one could let either response overwrite the
            // other's scroll state.
            self.loading_more = false;
            self.open_retry = false;
        }
        self.error = Some(error);
        self.fetch_error = fetch;
    }

    /// A landed REGISTRY update supersedes a shown error (a retried kill
    /// proves the failure gone): the host calls this only when the
    /// registry itself changed, not on unrelated dock repaints.
    pub fn clear_error(&mut self) {
        self.error = None;
        self.fetch_error = false;
    }

    /// One key id (the picker pattern: up/down move -- in the detail they
    /// scroll the output region -- Enter opens or runs, back returns,
    /// cancel closes).
    pub fn handle_key(&mut self, key: &str, kb: &KeybindingsManager) -> BashViewAction {
        if key == "ctrl+c" {
            return BashViewAction::Close;
        }
        let matches = kb.matcher(key);
        if matches("tui.select.cancel") {
            return BashViewAction::Close;
        }
        if matches("app.modal.back") {
            if self.mode == Mode::List {
                return BashViewAction::Close;
            }
            self.mode = Mode::List;
            self.error = None;
            self.reset_detail_output();
            return BashViewAction::None;
        }
        if matches("tui.select.up") {
            return self.move_selection(-1);
        }
        if matches("tui.select.down") {
            return self.move_selection(1);
        }
        if matches("tui.select.confirm") {
            return self.confirm_selection();
        }
        BashViewAction::None
    }

    /// Up/down: the list walks rows by id; the detail scrolls the output
    /// region (up toward the older lines, down back to the newest), and
    /// up at the top of the loaded window lazily loads more of the tail.
    fn move_selection(&mut self, delta: isize) -> BashViewAction {
        if self.mode == Mode::Detail {
            return self.scroll_output(delta);
        }
        if !self.activities.is_empty() {
            let next = self
                .selected
                .saturating_add_signed(delta)
                .min(self.activities.len() - 1);
            // Selection follows the first occurrence of an id, even when
            // the registry repeats one.
            self.selected = self.activities[..next]
                .iter()
                .position(|row| row.id == self.activities[next].id)
                .unwrap_or(next);
        }
        BashViewAction::None
    }

    /// Scroll the detail's output region: up lifts the window off the
    /// newest lines, down lowers it back; up at the loaded top issues the
    /// lazy load-more (the window doubles up to the wire's line cap) or
    /// stops at the retained buffer's beginning.
    fn scroll_output(&mut self, delta: isize) -> BashViewAction {
        let Some(output) = self.output_tail.as_ref().map(Vec::len) else {
            // The open fetch failed before anything loaded: an Up press
            // retries it (the shown fetch error has no other retry from
            // the detail view). While the open fetch is still in flight
            // (no error shown), Up does nothing.
            // One retry at a time: the claim holds until the retry
            // lands or fails, so key repeats never stack duplicate
            // same-generation fetches.
            if self.fetch_error && !self.open_retry {
                self.open_retry = true;
                return BashViewAction::OpenDetail {
                    id: self.activities[self.selected].id.clone(),
                    generation: self.detail_generation,
                };
            }
            return BashViewAction::None;
        };
        let height = self.detail_region_rows.get();
        if height == 0 {
            return BashViewAction::None;
        }
        let top = output.saturating_sub(height);
        let from_end = self.scroll_from_end.min(top);
        if delta < 0 {
            if from_end < top {
                self.scroll_from_end = from_end + 1;
                return BashViewAction::None;
            }
            // At the top of the loaded window: load more of the tail.
            if !self.tail_complete && !self.loading_more {
                let next = self.tail_window.saturating_mul(2).min(TAIL_LINES);
                if next > self.tail_window {
                    self.tail_window = next;
                    self.loading_more = true;
                    return BashViewAction::LoadMore {
                        id: self.activities[self.selected].id.clone(),
                        generation: self.detail_generation,
                        lines: next,
                    };
                }
                self.tail_complete = true;
            }
            BashViewAction::None
        } else {
            self.scroll_from_end = from_end.saturating_sub(1);
            BashViewAction::None
        }
    }

    /// Enter on the list opens the row's detail drill-in (the host fetches
    /// the output tail); Enter in the detail runs the cancel action.
    fn confirm_selection(&mut self) -> BashViewAction {
        let Some(activity) = self.activities.get(self.selected) else {
            return BashViewAction::None;
        };
        if self.mode == Mode::Detail {
            return if activity.running() {
                BashViewAction::Kill {
                    id: activity.id.clone(),
                }
            } else {
                BashViewAction::None
            };
        }
        let id = activity.id.clone();
        self.mode = Mode::Detail;
        self.detail_generation = self.detail_generation.wrapping_add(1);
        self.reset_detail_output();
        BashViewAction::OpenDetail {
            id,
            generation: self.detail_generation,
        }
    }

    /// The list's visible-row budget (the inline shape).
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
            self.activities.len(),
            reserved,
            1,
        )
    }

    fn error_rows(&self) -> usize {
        if self.error.is_some() {
            2
        } else {
            0
        }
    }

    /// Render the view's frame: the columned list or the detail drill-in.
    pub fn render(&self, theme: &Theme, width: usize, kb: &KeybindingsManager) -> Vec<Line> {
        match &self.mode {
            Mode::List => self.render_list(theme, width, kb),
            Mode::Detail => self.render_detail(theme, width, kb),
        }
    }

    /// The list pane: the title line with the live counts, the dim column
    /// header, one columned row per activity, the scroll indicator, and a
    /// single bottom hint line.
    fn render_list(&self, theme: &Theme, width: usize, kb: &KeybindingsManager) -> Vec<Line> {
        let running = self
            .activities
            .iter()
            .filter(|activity| activity.running())
            .count();
        let counts = vec![(ThemeColor::Success, format!("{running} running"))];
        let mut lines = pane_header_lines(theme, width, "Bash", &counts, None);
        if self.activities.is_empty() {
            lines.push(vec![
                Span::raw("  "),
                theme.fg_span(ThemeColor::Muted, "No background commands"),
            ]);
        } else {
            let columns = Columns::new(width, &self.activities);
            lines.push(columns.header_row(theme, width));
            let selected = self.selected;
            let visible = self.visible_items();
            let start = selected
                .saturating_sub(visible / 2)
                .min(self.activities.len().saturating_sub(visible));
            let end = (start + visible).min(self.activities.len());
            for (index, activity) in self.activities[start..end].iter().enumerate() {
                let is_selected = start + index == selected;
                lines.push(columns.activity_row(theme, width, activity, is_selected));
            }
            if visible > 0 && (start > 0 || end < self.activities.len()) {
                lines.push(vec![
                    Span::raw("  "),
                    theme.fg_span(
                        ThemeColor::Muted,
                        format!("({}/{})", selected + 1, self.activities.len()),
                    ),
                ]);
            }
        }
        lines = pane_footer(
            lines,
            theme,
            width,
            self.error.as_deref(),
            &Self::list_hint(kb),
        );
        // The budget math keeps every normal viewport exact; a terminal
        // shorter than the frame itself degrades by truncation -- the
        // pane never renders past its allocated rows.
        lines.truncate(self.viewport_rows.max(1));
        lines
    }

    /// The detail drill-in (the operator's refined shape): one metadata
    /// row (pid, started, duration, status), the exact command, and the
    /// fetched output in a scrollable region -- nothing else. A short
    /// viewport shrinks the command first, then the output region -- the
    /// action row and the hint never yield.
    fn render_detail(&self, theme: &Theme, width: usize, kb: &KeybindingsManager) -> Vec<Line> {
        let activity = &self.activities[self.selected];
        // The drill-in's command block is the EXACT command -- embedded
        // newlines and spacing stay verbatim -- with the non-newline
        // control characters scrubbed: a command carrying an escape
        // sequence never executes terminal control operations when
        // rendered.
        let command_exact = scrub_controls(&activity.command);
        // The registry offers only cancellation. The action and the run
        // hint appear together, and the budget reserves their actual rows.
        let (actions, run_hint) = if activity.running() {
            let cancel = action_row(
                theme,
                width,
                "Cancel command",
                "Terminate the running process",
                true,
            );
            let confirm = key_label(kb, "tui.select.confirm", "Enter");
            (Some([Vec::new(), cancel]), format!(" - {confirm} run"))
        } else {
            (None, String::new())
        };
        // The pane's fixed rows: the rule, the metadata row, the blank
        // under the command, the blank over the hint, the hint, the blank
        // below the hint, the actions block (blank + row), and the error
        // block when present. The command and the output region ride the
        // remaining budget in that order -- the output keeps at least one
        // row, so a long command clips before the region starves.
        let fixed = 6 + actions.as_ref().map_or(0, |rows| rows.len()) + self.error_rows();
        let budget = self.viewport_rows.saturating_sub(fixed);
        let command_width = width.saturating_sub(4).max(10);
        let command_wrapped = wrap_text(&command_exact, command_width);
        let command_rows = command_wrapped.len().min(budget.saturating_sub(1));
        let command_clipped = command_wrapped.len() > command_rows;
        let output_rows = budget.saturating_sub(command_rows);
        let mut lines = Vec::new();
        lines.push(vec![theme.fg_span(
            ThemeColor::BorderMuted,
            crate::glyphs::RULE.repeat(width.max(1)),
        )]);
        lines.push(metadata_row(theme, width, activity));
        if command_rows > 0 {
            // The trailing marker rides inside the block's own
            // budget (a clipped block spends exactly its lines +
            // marker): the clip never overspends the viewport, and
            // the command's tail is what a clip drops.
            let shown = command_rows - usize::from(command_clipped);
            for line in command_wrapped.into_iter().take(shown) {
                let mut row = vec![Span::raw("  ")];
                row.extend(line);
                lines.push(truncate_line(&row, width, ""));
            }
            if command_clipped {
                lines.push(vec![
                    Span::raw("  "),
                    theme.fg_span(ThemeColor::Dim, crate::glyphs::ELLIPSIS.to_string()),
                ]);
            }
        }
        lines.push(Vec::new());
        // The output region: the fetched window (scrollable -- the newest
        // lines ride at the bottom, the `...` marker rides over the
        // first row whenever content continues above, the `v`
        // marker rides under the last row while the window sits lifted
        // off the newest output), a fetching note while the open fetch is
        // in flight, or the empty-output note once it landed.
        if output_rows > 0 {
            let region_end = lines.len() + output_rows;
            let note =
                |text: &'static str| vec![Span::raw("  "), theme.fg_span(ThemeColor::Dim, text)];
            match self.output_tail.as_deref() {
                None => lines.push(note("Fetching output...")),
                Some([]) => lines.push(note("No output yet")),
                Some(output) => {
                    let len = output.len();
                    let from_end = self.scroll_from_end.min(len.saturating_sub(output_rows));
                    // The pre-marker window: the `output_rows` rows the
                    // region covers, lifted `from_end` lines off the
                    // newest output (0 = the newest line rides the
                    // region's bottom).
                    let window_start = len.saturating_sub(output_rows + from_end);
                    // More below: the window sits lifted off the newest
                    // output (a scrolled-up view). A marker replaces its
                    // edge row of the window, so a marker renders only
                    // while a content row survives beside it: a one-row
                    // region (the designed minimum under a long command)
                    // always shows the output line itself, never a
                    // marker-only row (and the subtractions never
                    // underflow).
                    let more_bottom = from_end > 0 && output_rows > 1;
                    // More above: older loaded lines the window scrolled
                    // past, or a lazily loadable tail window.
                    let more_top = (window_start > 0 || !self.tail_complete)
                        && output_rows - usize::from(more_bottom) > 1;
                    let content = output_rows - usize::from(more_top) - usize::from(more_bottom);
                    let start = window_start + usize::from(more_top);
                    let shown = content.min(len - start);
                    if more_top {
                        lines.push(marker_line(theme, width, crate::glyphs::ELLIPSIS));
                    }
                    for line in &output[start..start + shown] {
                        lines.push(truncate_line(
                            &vec![
                                Span::raw("  "),
                                theme.fg_span(ThemeColor::Muted, line.clone()),
                            ],
                            width,
                            "",
                        ));
                    }
                    if more_bottom {
                        lines.push(marker_line(theme, width, crate::glyphs::DOWN));
                    }
                }
            }
            lines.resize_with(region_end, Vec::new);
        }
        // The cancel action: one row while the command runs (the
        // region's scroll owns up/down; Enter runs it).
        lines.extend(actions.into_iter().flatten());
        lines = pane_footer(
            lines,
            theme,
            width,
            self.error.as_deref(),
            &Self::detail_hint(kb, &run_hint),
        );
        lines.truncate(self.viewport_rows.max(1));
        // The region receives only the rows left after the frame and
        // command, so even a sub-frame viewport has the exact height (0).
        self.detail_region_rows.set(output_rows);
        lines
    }
    /// The list's bottom hint line: the back and cancel keys both close
    /// from the list while both are bound, and an override that empties
    /// the back binding drops its key (the hint never advertises a key
    /// the handler does not take; the cancel fallback is the pane's
    /// core key).
    fn list_hint(kb: &KeybindingsManager) -> String {
        let cancel = key_label(kb, "tui.select.cancel", "Esc");
        let back = kb
            .first_key("app.modal.back")
            .map_or_default(|back| format!("{}/", format_key_text(&back)));
        format!(
            "{} move - {} open - {back}{cancel} close",
            movement_keys(kb),
            key_label(kb, "tui.select.confirm", "Enter"),
        )
    }

    /// The detail pane's bottom hint line: the region's scroll keys, and
    /// the run key only while the open row still offers its cancel
    /// action.
    fn detail_hint(kb: &KeybindingsManager, run_hint: &str) -> String {
        format!(
            "{} scroll{run_hint} - {} back - {} close",
            movement_keys(kb),
            key_label(kb, "app.modal.back", crate::glyphs::KEY_LEFT),
            key_label(kb, "tui.select.cancel", "Esc"),
        )
    }
}

fn key_label(kb: &KeybindingsManager, binding: &str, fallback: &str) -> String {
    kb.first_key(binding)
        .map_or_else(|| fallback.to_string(), |key| format_key_text(&key))
}

fn movement_keys(kb: &KeybindingsManager) -> String {
    format!(
        "{}/{}",
        key_label(kb, "tui.select.up", crate::glyphs::KEY_UP),
        key_label(kb, "tui.select.down", crate::glyphs::KEY_DOWN),
    )
}

#[cfg(test)]
mod tests;
