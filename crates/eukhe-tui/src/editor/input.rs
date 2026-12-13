//! Editor key dispatch: decodes TS-style key ids to editor actions through the
//! user's keybindings.

use super::text_utils::{char_at, decode_printable};
use super::{Editor, EditorEvent, JumpDirection};
use crate::command_paths::PathKey;

type Command = fn(&mut Editor);

// A press may carry several actions. The editor's order, not the order
// in the user's bind, determines the first action that takes the key.
fn first_command<T: Copy>(bound: impl Fn(&str) -> bool, commands: &[(&str, T)]) -> Option<T> {
    commands
        .iter()
        .find(|(id, _)| bound(id))
        .map(|(_, run)| *run)
}

const EDITS: &[(&str, Command)] = &[
    ("tui.editor.undo", Editor::undo),
    ("tui.editor.redo", Editor::redo),
    ("tui.editor.selectAll", Editor::select_all),
    ("tui.editor.cutSelection", |e| {
        e.write_selection(Editor::cut_selection);
    }),
    ("tui.editor.copySelection", |e| {
        e.write_selection(Editor::copy_selection);
    }),
    ("tui.editor.transposeChars", Editor::transpose_chars),
];

const SELECTION: &[(&str, Command)] = &[
    ("tui.editor.selectLeft", Editor::move_left),
    ("tui.editor.selectRight", Editor::move_right),
    ("tui.editor.selectUp", |e| e.move_vertical(-1)),
    ("tui.editor.selectDown", |e| e.move_vertical(1)),
    ("tui.editor.selectWordLeft", Editor::move_word_backwards),
    ("tui.editor.selectWordRight", Editor::move_word_forwards),
    ("tui.editor.selectLineStart", Editor::move_to_line_start),
    ("tui.editor.selectLineEnd", Editor::move_to_line_end),
    (
        "tui.editor.selectParagraphUp",
        Editor::move_paragraph_backward,
    ),
    (
        "tui.editor.selectParagraphDown",
        Editor::move_paragraph_forward,
    ),
    ("tui.editor.selectDocStart", Editor::move_to_doc_start),
    ("tui.editor.selectDocEnd", Editor::move_to_doc_end),
];

const DELETIONS: &[(&str, Command)] = &[
    ("tui.editor.deleteToLineEnd", Editor::delete_to_end_of_line),
    (
        "tui.editor.deleteToLineStart",
        Editor::delete_to_start_of_line,
    ),
    (
        "tui.editor.deleteWordBackward",
        Editor::delete_word_backwards,
    ),
    ("tui.editor.deleteWordForward", Editor::delete_word_forward),
];

#[derive(Clone, Copy)]
enum Action {
    Edit(Command),
    Delete(Command),
    Motion(Command),
    Jump(Command),
}

use Action::{Delete, Edit, Jump, Motion};

const ORDINARY: &[(&str, Action)] = &[
    ("tui.editor.yank", Edit(Editor::yank)),
    ("tui.editor.yankPop", Edit(Editor::yank_pop)),
    (
        "tui.editor.cursorLineStart",
        Motion(Editor::move_to_line_start),
    ),
    ("tui.editor.cursorLineEnd", Motion(Editor::move_to_line_end)),
    ("tui.editor.cursorDocStart", Jump(Editor::move_to_doc_start)),
    ("tui.editor.cursorDocEnd", Jump(Editor::move_to_doc_end)),
    (
        "tui.editor.cursorParagraphUp",
        Jump(Editor::move_paragraph_backward),
    ),
    (
        "tui.editor.cursorParagraphDown",
        Jump(Editor::move_paragraph_forward),
    ),
    (
        "tui.editor.cursorWordLeft",
        Motion(Editor::move_word_backwards),
    ),
    (
        "tui.editor.cursorWordRight",
        Motion(Editor::move_word_forwards),
    ),
    ("tui.input.newLine", Edit(Editor::add_new_line)),
    ("tui.input.submit", Edit(Editor::submit_key)),
    ("tui.editor.cursorUp", Motion(Editor::cursor_up)),
    ("tui.editor.cursorDown", Motion(Editor::cursor_down)),
    ("tui.editor.cursorRight", Edit(Editor::cursor_right)),
    ("tui.editor.cursorLeft", Motion(Editor::move_left)),
    ("tui.editor.pageUp", Motion(|e| e.page_scroll(-1))),
    ("tui.editor.pageDown", Motion(|e| e.page_scroll(1))),
    (
        "tui.editor.jumpForward",
        Motion(|e| e.jump_mode = Some(JumpDirection::Forward)),
    ),
    (
        "tui.editor.jumpBackward",
        Motion(|e| e.jump_mode = Some(JumpDirection::Backward)),
    ),
];

impl Editor {
    // ---- input dispatch ----------------------------------------------------

    /// Handle one key event (already decoded to a TS-style key id, e.g.
    /// "ctrl+k", or a literal character for printable input).
    pub fn handle_input(&mut self, input: &str) {
        let bound = self.keybindings.matcher(input);
        if let Some(direction) = self.jump_mode.take() {
            if bound("tui.editor.jumpForward") || bound("tui.editor.jumpBackward") {
                return;
            }
            if let Some(printable) = decode_printable(input).and_then(|text| text.chars().next()) {
                self.jump_to_char(printable, direction);
                return;
            }
        }

        if bound("tui.input.copy") {
            return;
        }
        // The selection families (standard editors' shift+arrow set; no TS
        // counterpart -- see selection.rs): every plain motion below
        // collapses the selection, so these arms run first.
        if let Some(run) = first_command(bound, EDITS) {
            run(self);
            return;
        }
        if let Some(motion) = first_command(bound, SELECTION) {
            // Selection motions move the cursor away from the completion
            // token: the dropdown closes instead of holding a stale
            // anchor for the next Enter.
            self.cancel_autocomplete();
            self.extend_selection(motion);
            return;
        }

        let cancel = bound("tui.select.cancel");
        let tab = bound("tui.input.tab");
        if let Some(state) = &mut self.autocomplete {
            if cancel {
                self.cancel_autocomplete();
                return;
            }
            if bound("tui.select.up") {
                state.move_up();
                return;
            }
            if bound("tui.select.down") {
                state.move_down();
                return;
            }
        }

        // A completion can fall through to the ordinary key (notably
        // Enter on a fully typed command). Resolve it before editing.
        let complete = tab || bound("tui.select.confirm");
        let command = Self::ordinary_command(input, bound);
        let key = if tab { PathKey::Tab } else { PathKey::Enter };
        if complete && self.complete_menu(key) {
            return;
        }
        if cancel && self.dismiss_prediction() {
            return;
        }
        if tab && self.autocomplete.is_none() {
            if !self.accept_prediction() {
                self.handle_tab_completion();
            }
            return;
        }
        match command {
            Some(Edit(run)) => run(self),
            Some(Delete(run)) => self.delete(run),
            Some(Motion(motion)) => self.move_plain(motion),
            Some(Jump(motion)) => {
                // Doc/paragraph jumps have no TS counterpart, so an open
                // completion dropdown has no anchor semantics for them: the
                // dropdown closes instead of staying stale at the old token.
                self.cancel_autocomplete();
                self.move_plain(motion);
            }
            None => {
                if let Some(printable) = decode_printable(input) {
                    self.insert_character(&printable);
                }
            }
        }
    }

    fn write_selection(&mut self, read: fn(&mut Editor) -> Option<String>) {
        if let Some(text) = read(self) {
            self.emit(EditorEvent::ClipboardWrite(text));
        }
    }

    fn complete_menu(&mut self, key: PathKey) -> bool {
        let Some(state) = &self.autocomplete else {
            return false;
        };
        let argument = state.kind == Some(crate::autocomplete::SuggestionKind::Argument);
        let selected = state.selected_item();
        // Enter on an argument menu whose token is empty or typed
        // in full runs the line as typed; Tab and a partial token
        // complete.
        if argument
            && key == PathKey::Enter
            && (state.prefix.is_empty()
                || selected
                    .as_ref()
                    .is_some_and(|item| item.value.eq_ignore_ascii_case(&state.prefix)))
        {
            self.cancel_autocomplete();
            return false;
        }
        let Some(item) = selected else {
            return false;
        };
        // A row of the command table at the end of a slash
        // command: the command paths decide (complete, descend,
        // submit).
        if item.path_row.is_some() && self.apply_path_key(key, item.path_row) {
            return true;
        }
        let is_typed_exact = self.is_slash_name_completion_at_prompt_start();
        self.push_undo_snapshot();
        self.last_action = None;
        // A completion rewrites the buffer at the cursor: the
        // selection collapses with it.
        self.selection_anchor = None;
        let prefix = self.autocomplete.as_ref().map_or("", |s| s.prefix.as_str());
        let result = self.apply_completion(&item, prefix);
        let completed_noop = is_typed_exact
            && result.cursor_line == self.cursor_line
            && result.cursor_col == self.cursor_col
            && result.lines == self.lines;
        self.lines = result.lines;
        self.cursor_line = result.cursor_line;
        self.set_cursor_col(result.cursor_col);
        self.cancel_autocomplete();
        if !completed_noop {
            self.emit(EditorEvent::Changed(self.get_text()));
            if argument {
                // The next place's rows (`/budget set ` lists
                // the keys).
                self.request_autocomplete(false, false);
            }
            return true;
        }
        // Exact slash command typed: fall through so Enter submits.
        false
    }

    fn ordinary_command(input: &str, bound: impl Fn(&str) -> bool + Copy) -> Option<Action> {
        if let Some(delete) = first_command(bound, DELETIONS) {
            return Some(Delete(delete));
        }
        if bound("tui.editor.deleteCharBackward") || input == "shift+backspace" {
            return Some(Delete(Self::handle_backspace));
        }
        if bound("tui.editor.deleteCharForward") || input == "shift+delete" {
            return Some(Delete(Self::handle_forward_delete));
        }
        first_command(bound, ORDINARY)
    }

    fn delete(&mut self, command: Command) {
        // A selection backspaces the selection, like every standard
        // editor (the whole selection is one undo step).
        if self.delete_selection().is_err() {
            self.history_index = -1;
            command(self);
        }
    }

    fn cursor_right(&mut self) {
        if !self.accept_prediction() {
            self.move_plain(Self::move_right);
        }
    }

    fn move_plain(&mut self, motion: Command) {
        self.clear_selection();
        motion(self);
    }

    fn submit_key(&mut self) {
        if self.disable_submit {
            return;
        }
        let current_line = &self.lines[self.cursor_line];
        if self.cursor_col > 0 && char_at(current_line, self.cursor_col - 1) == Some('\\') {
            self.delete(Self::handle_backspace);
            self.add_new_line();
            return;
        }
        // Enter at the end of a slash command: the command paths
        // submit it, or open the menu of a bare path with no default.
        if !self.apply_path_key(PathKey::Enter, None) {
            self.submit_value();
        }
    }

    fn cursor_up(&mut self) {
        let empty = self.is_empty();
        let first = empty || self.is_on_first_visual_line();
        if first && (empty || self.is_history_navigation_active()) {
            self.navigate_history(-1);
        } else if first {
            self.move_to_line_start();
        } else {
            self.move_vertical(-1);
        }
    }

    fn cursor_down(&mut self) {
        let last = self.is_on_last_visual_line();
        if self.is_history_navigation_active() && last {
            self.navigate_history(1);
        } else if last {
            self.move_to_line_end();
        } else {
            self.move_vertical(1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ed() -> Editor {
        Editor::new()
    }

    #[test]
    fn jump_mode() {
        let mut e = ed();
        e.set_text("hello world");
        e.move_to_line_start();
        e.handle_input("ctrl+]");
        e.handle_input("w");
        assert_eq!(e.get_cursor(), (0, 6));
    }

    /// A keystroke burst (typed command + Enter in one batch, the tmux
    /// send-keys pattern) submits as typed: the suggestion request is
    /// parked, so the dropdown never opens between the keys.
    #[test]
    fn typed_slash_burst_submits_as_typed() {
        let mut e = ed();
        for key in ["/", "a", "u", "t", "o"] {
            e.handle_input(key);
        }
        assert!(!e.is_showing_autocomplete(), "dropdown parks its request");
        e.handle_input("enter");
        let events = e.take_events();
        let submitted = events
            .iter()
            .filter_map(|event| match event {
                EditorEvent::Submitted(text) => Some(text.as_str()),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(submitted, vec!["/auto"]);
        assert_eq!(e.get_text(), "");
    }

    /// A typed ZWJ family sequence lands in the buffer byte-exact (the
    /// 2026-09-22 harness reproduction of the audit crash class verified
    /// the editor MODEL is correct end to end: one key event per cluster
    /// char, each char inserted at the cursor).
    #[test]
    fn typed_zwj_family_lands_intact() {
        let mut e = ed();
        for ch in "\u{1f468}\u{200d}\u{1f469}\u{200d}\u{1f467}\u{200d}\u{1f466}x".chars() {
            e.handle_input(&ch.to_string());
        }
        eprintln!("text: {:?}", e.get_text());
        eprintln!("lines: {:?}", e.lines);
        assert_eq!(
            e.get_text(),
            "\u{1f468}\u{200d}\u{1f469}\u{200d}\u{1f467}\u{200d}\u{1f466}x"
        );
    }
}
