//! The resource-configuration modal (TS `ConfigSelectorComponent`): a
//! filterable, grouped checkbox list over session resources with Space to
//! toggle and Esc to close. Data comes from the caller as flat rows; this
//! module owns filtering, selection, and the terminal loop, and renders
//! through the shared menu-panel grammar (the search field, the marker
//! rows, the scroll and hint status rows) into the inline live area.

use anyhow::Result;
use crossterm::event::{Event, KeyEvent};
use crossterm::terminal::{self};
use std::time::{Duration, Instant};

use crate::keybindings::KeybindingsManager;
use crate::keys::key_event_to_id;
use crate::menu_panel::{key_hint, MenuSegment};
use crate::search_input::SearchInput;
use crate::theme::{Theme, ThemeColor};
use crate::{Line, Span};

/// One flat selector row. `Item` rows carry the caller's identity key and
/// the texts the filter matches against (display name, resource type
/// label, path -- the TS filter fields).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SelectorRow {
    Group(String),
    Subgroup(String),
    Item {
        key: String,
        label: String,
        checked: bool,
        type_label: String,
        path: String,
    },
}

/// The outcome of one key press while the selector owns the terminal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SelectorAction {
    /// Esc: close the view.
    Close,
    /// `app.clear`: exit the process (TS #2493 makes the exit key
    /// remappable instead of a literal ctrl+c).
    Exit,
    /// Space/Enter on an item: the caller should persist `enabled` for
    /// `key`; the selector has already flipped its row.
    Toggle { key: String, enabled: bool },
}

/// The maximum rows the list shows at once (TS `maxVisible`).
const MAX_VISIBLE: usize = 15;

/// Up takes precedence when a user binds both directions to the same key.
pub(crate) fn selection_step(kb: &KeybindingsManager, key: &str) -> Option<isize> {
    let matches = kb.matcher(key);
    if matches("tui.select.up") {
        Some(-1)
    } else if matches("tui.select.down") {
        Some(1)
    } else {
        None
    }
}

/// A circular list keeps its cursor at zero while empty.
pub(crate) fn wrapped_index(selected: usize, delta: isize, count: usize) -> usize {
    if count == 0 {
        return 0;
    }
    (selected as isize + delta).rem_euclid(count as isize) as usize
}

/// Center the selection, keeping a full window at either edge.
pub(crate) fn list_window(selected: usize, total: usize, visible: usize) -> (usize, usize) {
    let start = selected
        .saturating_sub(visible / 2)
        .min(total.saturating_sub(visible));
    (start, (start + visible).min(total))
}

/// The selector's frame chrome: which surface is being picked. The list,
/// filter, and selection behavior are shared; only the frame title and its
/// key-hint vocabulary differ.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SelectorKind {
    /// The resource-configuration modal (`eukhe config`): checkbox
    /// semantics, Space toggles.
    ResourceConfig,
    /// The `/effort` picker: single-select semantics, Enter applies.
    Effort,
    /// The `/workflows size` picker: single-select semantics, Enter
    /// applies.
    WorkflowSize,
}

struct SelectorFrame {
    title: &'static str,
    placeholder: &'static str,
    empty: &'static str,
    primary_hint: Option<String>,
}

impl SelectorKind {
    fn frame(self, kb: &KeybindingsManager) -> SelectorFrame {
        let select = || key_hint(kb, &["tui.select.confirm"], "select");
        match self {
            Self::ResourceConfig => SelectorFrame {
                title: "Resource Configuration",
                placeholder: "Type to filter resources",
                empty: "No resources found",
                primary_hint: Some("Space toggle".to_string()),
            },
            Self::Effort => SelectorFrame {
                title: "Thinking Level",
                placeholder: "Type to filter levels",
                empty: "No matching levels",
                primary_hint: select(),
            },
            Self::WorkflowSize => SelectorFrame {
                title: "Workflow Size",
                placeholder: "Type to filter sizes",
                empty: "No matching sizes",
                primary_hint: select(),
            },
        }
    }
}

/// The selector state: rows, the active filter, and the cursor position
/// within the filtered view.
#[derive(Debug, Clone)]
pub struct ConfigSelector {
    kind: SelectorKind,
    rows: Vec<SelectorRow>,
    filtered: Vec<usize>,
    search: SearchInput,
    selected: usize,
}

impl ConfigSelector {
    /// Build the resource-configuration selector from flat rows (group,
    /// subgroup, item order).
    #[must_use]
    pub fn new(rows: Vec<SelectorRow>) -> Self {
        Self::with_kind(rows, SelectorKind::ResourceConfig)
    }

    /// Build the selector for a specific surface (`/effort` uses
    /// [`SelectorKind::Effort`]).
    #[must_use]
    pub fn with_kind(rows: Vec<SelectorRow>, kind: SelectorKind) -> Self {
        let filtered = (0..rows.len()).collect();
        let mut selector = ConfigSelector {
            kind,
            rows,
            filtered,
            search: SearchInput::new(),
            selected: 0,
        };
        selector.select_first_item();
        selector
    }

    /// The selector's frame kind.
    #[must_use]
    pub fn kind(&self) -> SelectorKind {
        self.kind
    }

    /// The current filter query.
    #[must_use]
    pub fn query(&self) -> &str {
        self.search.value()
    }

    /// Replace the filter query in one step (the `/model <search>` prefill;
    /// typing the same characters one key at a time cannot express a
    /// space, which the key loop treats as toggle). The caret lands at
    /// the prefill's end, so the next keystroke extends it.
    pub fn set_query(&mut self, query: &str) {
        self.search.prefill(query);
        self.apply_filter();
    }

    /// A bracketed paste into the filter (TS the search `Input`'s paste).
    pub fn paste(&mut self, text: &str) {
        self.search.paste(text);
        self.apply_filter();
    }

    /// The checked state of one item row.
    #[must_use]
    pub fn checked(&self, key: &str) -> Option<bool> {
        self.rows.iter().find_map(|row| match row {
            SelectorRow::Item {
                key: row_key,
                checked,
                ..
            } => (row_key == key).then_some(*checked),
            _ => None,
        })
    }

    /// Move the selection to one filtered position when it holds an item
    /// row (the arrow keys' exact movement, no toggle): group and
    /// subgroup rows keep the selection where it was.
    pub fn select_position(&mut self, position: usize) {
        if self.is_item(position) {
            self.selected = position;
        }
    }

    /// The filtered positions the list window renders (`list_rows` walks
    /// exactly this window).
    #[must_use]
    pub fn visible_window(&self) -> (usize, usize) {
        list_window(self.selected, self.filtered.len(), MAX_VISIBLE)
    }

    /// One mouse wheel notch: the selection moves three items.
    pub fn wheel(&mut self, direction: crate::screen_mode::WheelDirection) {
        let step = match direction {
            crate::screen_mode::WheelDirection::Up => -1,
            crate::screen_mode::WheelDirection::Down => 1,
        };
        for _ in 0..crate::screen_mode::WHEEL_ROWS {
            self.move_item(step);
        }
    }

    /// Inline single-select pickers always cancel on Ctrl+C; the standalone
    /// resource selector instead follows its remappable exit binding.
    pub(crate) fn pick<T>(
        &mut self,
        key: &str,
        kb: &KeybindingsManager,
        cancel: T,
        idle: T,
        apply: impl FnOnce(String) -> T,
    ) -> T {
        if key == "ctrl+c" {
            return cancel;
        }
        match self.handle_key(key, kb) {
            Some(SelectorAction::Close | SelectorAction::Exit) => cancel,
            Some(SelectorAction::Toggle { key, .. }) => apply(key),
            None => idle,
        }
    }

    /// One key id, TS `ResourceList.handleInput`.
    pub fn handle_key(&mut self, key: &str, kb: &KeybindingsManager) -> Option<SelectorAction> {
        if let Some(step) = selection_step(kb, key) {
            self.move_item(step);
            return None;
        }
        let matches = kb.matcher(key);
        if matches("tui.select.pageUp") {
            let target = self.selected.saturating_sub(MAX_VISIBLE);
            self.select_item(target..self.filtered.len());
            return None;
        }
        if matches("tui.select.pageDown") {
            let target = (self.selected + MAX_VISIBLE).min(self.filtered.len().saturating_sub(1));
            self.select_item((0..=target).rev());
            return None;
        }
        if matches("tui.select.cancel") {
            return Some(SelectorAction::Close);
        }
        if matches("app.clear") {
            return Some(SelectorAction::Exit);
        }
        if key == "space" || matches("tui.select.confirm") {
            return self.toggle_selected();
        }
        // TS `ConfigSelectorComponent.handleInput`'s final arm: every
        // other key id goes whole to the search `Input`.
        let previous = self.search.value().to_string();
        self.search.handle_key(key, kb);
        if self.search.value() != previous {
            self.apply_filter();
        }
        None
    }

    /// Flip the selected item and report the caller-visible toggle.
    fn toggle_selected(&mut self) -> Option<SelectorAction> {
        let index = self.filtered.get(self.selected).copied()?;
        let SelectorRow::Item { key, checked, .. } = &mut self.rows[index] else {
            return None;
        };
        *checked = !*checked;
        Some(SelectorAction::Toggle {
            key: key.clone(),
            enabled: *checked,
        })
    }

    /// Both page jumps and single steps stop at the first item in the
    /// requested direction, staying put when only headers remain.
    fn select_item(&mut self, mut positions: impl Iterator<Item = usize>) {
        if let Some(position) = positions.find(|&index| self.is_item(index)) {
            self.selected = position;
        }
    }

    fn is_item(&self, filtered_index: usize) -> bool {
        self.filtered
            .get(filtered_index)
            .is_some_and(|row_index| matches!(self.rows[*row_index], SelectorRow::Item { .. }))
    }

    fn move_item(&mut self, step: isize) {
        if step < 0 {
            self.select_item((0..self.selected).rev());
        } else {
            self.select_item(self.selected + 1..self.filtered.len());
        }
    }

    /// Select the first item row of the filtered view (TS `selectFirstItem`).
    fn select_first_item(&mut self) {
        self.selected = 0;
        self.select_item(0..self.filtered.len());
    }

    /// Rebuild the filtered view: items matching the query, plus the group
    /// and subgroup rows that contain them (TS `filterItems`).
    fn apply_filter(&mut self) {
        self.filtered.clear();
        if self.search.value().trim().is_empty() {
            self.filtered.extend(0..self.rows.len());
        } else {
            let query = self.search.value().to_lowercase();
            // Emit each pending header only with its first matching item.
            let mut group = None;
            let mut subgroup = None;
            for (index, row) in self.rows.iter().enumerate() {
                match row {
                    SelectorRow::Group(_) => {
                        group = Some(index);
                        subgroup = None;
                    }
                    SelectorRow::Subgroup(_) => subgroup = Some(index),
                    SelectorRow::Item {
                        label,
                        type_label,
                        path,
                        ..
                    } => {
                        if [label, type_label, path]
                            .iter()
                            .any(|field| field.to_lowercase().contains(&query))
                        {
                            self.filtered.extend(group.take());
                            self.filtered.extend(subgroup.take());
                            self.filtered.push(index);
                        }
                    }
                }
            }
        }
        self.select_first_item();
    }

    /// The selector's rendered rows for `render` (TS `ResourceList.render`
    /// through the shared menu-panel grammar: the `>` marker rows with the
    /// selection band, the group headers, the scroll indicator, the
    /// no-match row).
    fn list_rows(&self, theme: &Theme, width: usize, empty: &str) -> Vec<Line> {
        let mut lines: Vec<Line> = Vec::new();
        if self.filtered.is_empty() {
            lines.push(crate::menu_panel::no_match_row(theme, width, empty));
            return lines;
        }
        let (start, end) = self.visible_window();
        for (position, row_index) in self.filtered[start..end].iter().enumerate() {
            let position = start + position;
            let row = &self.rows[*row_index];
            match row {
                SelectorRow::Group(label) => lines.push(crate::width::truncate_line(
                    &vec![
                        Span::raw("  "),
                        theme.fg_span(ThemeColor::Accent, label.clone()),
                    ],
                    width,
                    "",
                )),
                SelectorRow::Subgroup(label) => lines.push(crate::width::truncate_line(
                    &vec![
                        Span::raw("    "),
                        theme.fg_span(ThemeColor::Dim, label.clone()),
                    ],
                    width,
                    "",
                )),
                SelectorRow::Item {
                    label,
                    checked,
                    type_label,
                    ..
                } => {
                    let selected = position == self.selected;
                    let checkbox = if *checked {
                        theme.fg_span(ThemeColor::Success, "[x]")
                    } else {
                        theme.fg_span(ThemeColor::Dim, "[ ]")
                    };
                    let primary = vec![checkbox, Span::raw(" "), Span::raw(label.clone())];
                    let trailing = (!type_label.is_empty()).then(|| MenuSegment::muted(type_label));
                    lines.push(crate::menu_panel::menu_row(
                        theme,
                        width,
                        primary,
                        trailing.as_slice(),
                        selected,
                    ));
                }
            }
        }
        if self.filtered.len() > MAX_VISIBLE {
            let count_items = |rows: &[usize]| {
                rows.iter()
                    .filter(|&&index| matches!(self.rows[index], SelectorRow::Item { .. }))
                    .count()
            };
            let (through_selection, remaining) = self.filtered.split_at(self.selected + 1);
            let current = count_items(through_selection);
            let item_count = current + count_items(remaining);
            lines.push(crate::menu_panel::scroll_row(
                theme, width, current, item_count,
            ));
        }
        lines
    }

    /// The full modal frame: the title, the shared bordered search field,
    /// the grouped list, and the key hint (the shared menu-panel grammar).
    #[must_use]
    pub fn render(&self, theme: &Theme, width: usize, kb: &KeybindingsManager) -> Vec<Line> {
        let frame = self.kind.frame(kb);
        let title = vec![theme.fg_span(ThemeColor::Accent, frame.title)];
        let mut lines = vec![Vec::new(), title, Vec::new()];
        lines.extend(crate::menu_panel::search_field_lines(
            theme,
            width,
            self.search.value(),
            self.search.cursor(),
            true,
            frame.placeholder,
        ));
        lines.extend(self.list_rows(theme, width, frame.empty));
        lines.push(Vec::new());
        let hints = [
            frame.primary_hint,
            key_hint(kb, &["tui.select.cancel"], "close"),
        ];
        let hint = hints
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(crate::glyphs::SEP);
        lines.push(crate::menu_panel::hint_row(theme, width, &hint));
        lines
    }
}

/// Options for the selector's terminal loop.
pub struct ConfigSelectorOptions {
    pub theme: Theme,
    pub keybindings: KeybindingsManager,
    /// Inline or fullscreen (`terminal.fullscreen`).
    pub screen_mode: crate::screen_mode::ScreenMode,
    /// Headless verification seam: leave the loop after this many ms.
    pub auto_exit_ms: Option<u64>,
}

impl ConfigSelectorOptions {
    #[must_use]
    pub fn new(
        theme: Theme,
        keybindings: KeybindingsManager,
        screen_mode: crate::screen_mode::ScreenMode,
    ) -> Self {
        ConfigSelectorOptions {
            theme,
            keybindings,
            screen_mode,
            auto_exit_ms: None,
        }
    }
}

/// Run the selector until Esc (close) or Ctrl+C (exit) in the inline
/// live area (or, fullscreen, the alternate screen): redraws on every
/// key and toggle, `on_toggle` persists each flip. The selector is
/// transient: its frame is erased on leave.
///
/// Every error return funnels through the one exit restore: an early `?`
/// after the mount (a draw failure, a persist error in `on_toggle`) must
/// not hand the shell a terminal still in TUI state.
///
/// # Errors
///
/// Returns `Err` when the selector surface fails to mount or run
/// (raw-mode enable, enhanced-key enable, a terminal write, or an
/// `on_toggle` persist error); the terminal is restored on every error
/// path.
pub fn run_config_selector(
    selector: ConfigSelector,
    options: ConfigSelectorOptions,
    on_toggle: &mut dyn FnMut(&str, bool) -> Result<()>,
) -> Result<()> {
    match run_selector_surface(selector, options, on_toggle) {
        Ok(()) => Ok(()),
        Err(error) => {
            crate::exit_restore::restore_terminal();
            Err(error)
        }
    }
}

fn run_selector_surface(
    mut selector: ConfigSelector,
    options: ConfigSelectorOptions,
    on_toggle: &mut dyn FnMut(&str, bool) -> Result<()>,
) -> Result<()> {
    crossterm::style::force_color_output(true);
    // A panic anywhere between the mount below and the deliberate
    // teardown must still hand the terminal back whole (the same
    // unwind-guard contract the session surface arms).
    let _surface_restore = crate::exit_restore::SurfaceRestore::armed();
    // A pending Ctrl+S stop must lift before the first frame: Linux lifts
    // it when the raw write's `cfmakeraw` clears IXON, xnu does not, so
    // the explicit lift follows the raw write (see the flow e2e's launch
    // route).
    terminal::enable_raw_mode()?;
    eukhe_types::platform::terminal::restart_output();
    // The selector surface owns the same enhanced-key modes as the session
    // (TS `ProcessTerminal.start`): a pasted filter query arrives as one
    // chunk instead of per-line keystrokes.
    crate::enhanced_keys::enable(&mut std::io::stdout())?;
    let (columns, rows) = terminal::size()?;
    let mut term = crate::screen_mode::SurfaceTerminal::new(options.screen_mode, columns, rows);
    let theme = options.theme;
    let kb = options.keybindings;
    let start = Instant::now();
    // The escape guard the session readers run: a report or key sequence
    // split across reads never types its body into the filter.
    let mut guard = crate::sequence_guard::SequenceGuard::default();
    // Only an input changes the frame: an idle poll tick paints nothing.
    let mut dirty = true;
    'run: loop {
        if dirty {
            let (width, height) = terminal::size()?;
            let mut frame: Vec<Line> = selector.render(&theme, usize::from(width), &kb);
            frame.truncate(usize::from(height));
            term.paint(&mut std::io::stdout().lock(), frame, None, width, height)?;
            dirty = false;
        }
        let tick = Duration::from_millis(50);
        let wait = guard
            .poll_deadline(Instant::now())
            .map_or(tick, |hold| hold.min(tick));
        let events = if crossterm::event::poll(wait)? {
            guard.feed(crossterm::event::read()?, Instant::now())
        } else {
            guard.flush_expired(Instant::now())
        };
        for event in events {
            dirty = true;
            let action = match event {
                Event::Key(key) => handle_key_event(&mut selector, key, &kb),
                Event::Paste(text) => {
                    selector.paste(&text);
                    None
                }
                // A resize repaints the frame whole at the new size.
                Event::Resize(width, height) => {
                    term.resize(&mut std::io::stdout().lock(), width, height)?;
                    None
                }
                // Wheel reports arrive only in fullscreen.
                Event::Mouse(mouse) => {
                    if let Some(direction) = crate::screen_mode::wheel_scroll(mouse) {
                        selector.wheel(direction);
                    }
                    None
                }
                Event::FocusGained | Event::FocusLost => None,
            };
            match action {
                Some(SelectorAction::Close) => break 'run,
                Some(SelectorAction::Exit) => {
                    term.clear(&mut std::io::stdout().lock())?;
                    crate::exit_restore::restore_terminal();
                    std::process::exit(0);
                }
                Some(SelectorAction::Toggle { key, enabled }) => {
                    on_toggle(&key, enabled)?;
                }
                None => {}
            }
        }
        if let Some(ms) = options.auto_exit_ms {
            if start.elapsed() >= Duration::from_millis(ms) {
                break;
            }
        }
    }
    term.clear(&mut std::io::stdout().lock())?;
    crate::exit_restore::restore_terminal();
    Ok(())
}

fn handle_key_event(
    selector: &mut ConfigSelector,
    key: KeyEvent,
    kb: &KeybindingsManager,
) -> Option<SelectorAction> {
    // TS #2493: ctrl+c is a keybinding, not a literal - the exit rides
    // `app.clear` and the close rides `tui.select.cancel` (whose default
    // includes ctrl+c), so remapping either re-routes the key here too
    // instead of leaving a hard-coded ctrl+c exit ahead of the table.
    let id = key_event_to_id(&key)?;
    selector.handle_key(&id, kb)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kb() -> KeybindingsManager {
        KeybindingsManager::new()
    }

    fn theme() -> Theme {
        Theme::builtin("forge", crate::theme::ColorMode::TrueColor)
    }

    fn rows() -> Vec<SelectorRow> {
        vec![
            SelectorRow::Group("Resources".to_string()),
            SelectorRow::Item {
                key: "kernel".to_string(),
                label: "Kernel".to_string(),
                checked: true,
                type_label: "tool".to_string(),
                path: "eukhe-core/kernel".to_string(),
            },
            SelectorRow::Item {
                key: "browser".to_string(),
                label: "Browser".to_string(),
                checked: false,
                type_label: "tool".to_string(),
                path: "eukhe-core/browser".to_string(),
            },
        ]
    }

    #[test]
    fn escape_closes_and_space_toggles() {
        let mut selector = ConfigSelector::new(rows());
        assert_eq!(
            selector.handle_key("escape", &kb()),
            Some(SelectorAction::Close)
        );
        let mut selector = ConfigSelector::new(rows());
        assert_eq!(
            selector.handle_key("space", &kb()),
            Some(SelectorAction::Toggle {
                key: "kernel".to_string(),
                enabled: false
            })
        );
        assert_eq!(selector.checked("kernel"), Some(false));
    }

    /// TS `ConfigSelectorComponent.handleInput`'s final arm hands every
    /// non-intercepted key to the search `Input`, so the word and line
    /// kills (ctrl+w, ctrl+u) edit the filter.
    #[test]
    fn word_and_line_edits_reach_the_filter() {
        let mut selector = ConfigSelector::new(rows());
        for key in ["k", "e", "r", "n", "e", "l"] {
            selector.handle_key(key, &kb());
        }
        assert_eq!(selector.query(), "kernel");
        selector.handle_key("ctrl+w", &kb());
        assert_eq!(selector.query(), "", "ctrl+w deletes the typed word");
        for key in ["b", "r", "o", "w", "s", "e", "r"] {
            selector.handle_key(key, &kb());
        }
        assert_eq!(selector.query(), "browser");
        selector.handle_key("ctrl+u", &kb());
        assert_eq!(selector.query(), "", "ctrl+u clears the line");
    }

    /// The filter's full grammar: home+delete edits the head, undo takes
    /// an edit back (TS the search `Input`'s bindings on the whole key
    /// ids).
    #[test]
    fn cursor_and_undo_bindings_reach_the_filter() {
        let mut selector = ConfigSelector::new(rows());
        for key in ["a", "b", "c"] {
            selector.handle_key(key, &kb());
        }
        assert_eq!(selector.query(), "abc");
        selector.handle_key("home", &kb());
        selector.handle_key("delete", &kb());
        assert_eq!(selector.query(), "bc", "home+delete removes the head");
        selector.handle_key("ctrl+-", &kb());
        assert_eq!(selector.query(), "abc", "undo takes the delete back");
    }

    /// The no-match edge state recovers through the same grammar: a
    /// garbage query that empties the list backspaces away, and the rows
    /// return.
    #[test]
    fn the_no_match_state_recovers_through_backspace() {
        let mut selector = ConfigSelector::new(rows());
        for key in ["z", "z"] {
            selector.handle_key(key, &kb());
        }
        assert!(selector.filtered.is_empty(), "garbage matches no row");
        selector.handle_key("backspace", &kb());
        selector.handle_key("backspace", &kb());
        assert_eq!(selector.query(), "");
        assert_eq!(selector.filtered.len(), rows().len(), "every row returns");
    }

    /// The frame renders through the shared menu grammar: the title, the
    /// search field, the marker row, and the hint status row (the hints
    /// ride the bottom row, not a header line).
    #[test]
    fn the_frame_renders_through_the_shared_menu_grammar() {
        let selector = ConfigSelector::new(rows());
        let lines = selector.render(&theme(), 80, &kb());
        let rendered: Vec<String> = lines
            .iter()
            .map(|line| line.iter().map(|span| span.content.as_str()).collect())
            .collect();
        assert!(rendered
            .iter()
            .any(|row| row.contains("Resource Configuration")));
        assert!(rendered.iter().any(|row| row.contains("[x] Kernel")));
        assert!(rendered
            .iter()
            .any(|row| row.contains(&format!("Space toggle{}Esc close", crate::glyphs::SEP))));
    }
}

#[cfg(test)]
mod keybind_tests {
    use super::*;
    use crate::keybindings::KeybindingsConfig;

    fn selector() -> ConfigSelector {
        ConfigSelector::new(vec![SelectorRow::Item {
            key: "0".to_string(),
            label: "resource one".to_string(),
            checked: false,
            type_label: "mcp".to_string(),
            path: "/tmp/one".to_string(),
        }])
    }

    fn manager(entries: &[(&str, &[&str])]) -> KeybindingsManager {
        let mut bindings = KeybindingsConfig::new();
        for (id, keys) in entries {
            bindings.insert(
                (*id).to_string(),
                keys.iter().map(|k| (*k).to_string()).collect(),
            );
        }
        KeybindingsManager::with_user_bindings(&bindings)
    }

    /// TS #2493: with the default bindings ctrl+c rides
    /// `tui.select.cancel` (its default includes the key), so the
    /// selector CLOSES on it exactly like the TS component -- the exit
    /// branch sits behind the cancel check, in the TS order.
    #[test]
    fn default_bindings_close_on_ctrl_c() {
        let mut selector = selector();
        let kb = KeybindingsManager::new();
        assert_eq!(
            selector.handle_key("ctrl+c", &kb),
            Some(SelectorAction::Close),
            "the cancel default owns ctrl+c first, like TS"
        );
        assert_eq!(
            selector.handle_key("escape", &kb),
            Some(SelectorAction::Close)
        );
    }

    /// TS #2493: the exit is a real keybinding -- remap `tui.select.cancel`
    /// away from ctrl+c and the freed key now reaches `app.clear` and
    /// EXITS instead of closing (the pre-fix literal ignored the table).
    #[test]
    fn a_remapped_cancel_routes_ctrl_c_to_the_exit_binding() {
        let mut selector = selector();
        let kb = manager(&[("tui.select.cancel", &["escape"])]);
        assert_eq!(
            selector.handle_key("ctrl+c", &kb),
            Some(SelectorAction::Exit),
            "the freed ctrl+c now rides app.clear and exits"
        );
        assert_eq!(
            selector.handle_key("escape", &kb),
            Some(SelectorAction::Close)
        );
    }

    /// A remapped `app.clear` exits on its own key while ctrl+c keeps
    /// closing through the cancel default.
    #[test]
    fn a_remapped_app_clear_exits_on_its_own_key() {
        let mut selector = selector();
        let kb = manager(&[("app.clear", &["ctrl+q"])]);
        assert_eq!(
            selector.handle_key("ctrl+q", &kb),
            Some(SelectorAction::Exit),
            "the remapped app.clear key exits"
        );
        assert_eq!(
            selector.handle_key("ctrl+c", &kb),
            Some(SelectorAction::Close),
            "the cancel default still owns ctrl+c"
        );
    }

    /// A rebound `tui.editor.deleteCharBackward` moves with the table
    /// (TS the search `Input`'s binding): the remapped key edits the
    /// filter and the freed key no longer deletes.
    #[test]
    fn a_remapped_backspace_binding_edits_the_filter() {
        let mut selector = selector();
        let kb = manager(&[("tui.editor.deleteCharBackward", &["ctrl+h"])]);
        for key in ["a", "b"] {
            selector.handle_key(key, &kb);
        }
        selector.handle_key("ctrl+h", &kb);
        assert_eq!(selector.query(), "a", "the remapped binding deletes");
        selector.handle_key("backspace", &kb);
        assert_eq!(
            selector.query(),
            "a",
            "the freed backspace matches no binding and never edits"
        );
    }

    /// With both bindings remapped away from ctrl+c the key is a plain
    /// no-op (a control character never edits the filter): nothing
    /// hard-codes it anymore.
    #[test]
    fn ctrl_c_is_a_noop_once_both_bindings_move_off_it() {
        let mut selector = selector();
        let kb = manager(&[
            ("tui.select.cancel", &["escape"]),
            ("app.clear", &["ctrl+q"]),
        ]);
        assert_eq!(
            selector.handle_key("ctrl+c", &kb),
            None,
            "ctrl+c matches no binding and never reaches the filter"
        );
        assert_eq!(selector.query(), "", "the control key edited nothing");
    }
}
