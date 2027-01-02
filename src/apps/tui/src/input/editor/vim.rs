use eukhe_bend::rules::vim as vim_core;

use super::{Editor, EditorEvent, LastAction};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum VimMode {
  Normal,
  Insert,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Operator {
  Delete,
  Yank,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct VimState {
  pub(crate) enabled: bool,
  mode: VimMode,
  operator: Option<Operator>,
}

impl Default for VimState {
  fn default() -> Self {
    Self {
      enabled: false,
      mode: VimMode::Insert,
      operator: None,
    }
  }
}

impl Editor {
  pub fn set_vim_enabled(&mut self, enabled: bool) {
    self.vim.enabled = enabled;
    let command = if enabled {
      vim_core::Command::Escape
    } else {
      vim_core::Command::InsertCommand
    };
    self.transition_vim(command);
  }

  fn core_vim_state(&self) -> vim_core::State {
    match (self.vim.mode, self.vim.operator) {
      (VimMode::Normal, None) => vim_core::State::NormalNone,
      (VimMode::Normal, Some(Operator::Delete)) => vim_core::State::NormalDelete,
      (VimMode::Normal, Some(Operator::Yank)) => vim_core::State::NormalYank,
      (VimMode::Insert, _) => vim_core::State::InsertNone,
    }
  }

  fn apply_core_vim_state(&mut self, state: vim_core::State) {
    match state {
      vim_core::State::NormalNone => {
        self.vim.mode = VimMode::Normal;
        self.vim.operator = None;
      }
      vim_core::State::NormalDelete => {
        self.vim.mode = VimMode::Normal;
        self.vim.operator = Some(Operator::Delete);
      }
      vim_core::State::NormalYank => {
        self.vim.mode = VimMode::Normal;
        self.vim.operator = Some(Operator::Yank);
      }
      vim_core::State::InsertNone => {
        self.vim.mode = VimMode::Insert;
        self.vim.operator = None;
      }
    }
  }

  fn transition_vim(&mut self, command: vim_core::Command) -> bool {
    match vim_core::step(self.core_vim_state(), command) {
      Ok(state) => {
        self.apply_core_vim_state(state);
        true
      }
      Err(_) => false,
    }
  }

  pub fn toggle_vim_mode(&mut self) -> bool {
    let enabled = !self.vim.enabled;
    self.set_vim_enabled(enabled);
    enabled
  }

  #[must_use]
  pub fn vim_mode_label(&self) -> Option<&'static str> {
    if !self.vim.enabled {
      return None;
    }
    Some(match self.vim.mode {
      VimMode::Normal => "Normal",
      VimMode::Insert => "Insert",
    })
  }

  pub(crate) fn vim_handle_input(&mut self, input: &str) -> bool {
    if !self.vim.enabled {
      return false;
    }
    match self.vim.mode {
      VimMode::Insert => {
        if input == "escape" {
          let transitioned = self.transition_vim(vim_core::Command::Escape);
          if self.cursor_col > self.line_start_col(self.cursor_line) {
            self.move_left();
          }
          transitioned
        } else {
          self.transition_vim(vim_core::Command::Other);
          false
        }
      }
      VimMode::Normal => self.vim_handle_normal(input),
    }
  }

  fn vim_handle_normal(&mut self, input: &str) -> bool {
    if input == "escape" {
      self.clear_selection();
      self.transition_vim(vim_core::Command::Escape);
      return true;
    }
    if input == "enter" {
      self.submit_key();
      return true;
    }
    if let Some(operator) = self.vim.operator {
      let command = match (operator, input) {
        (Operator::Delete, "d") => vim_core::Command::StartDelete,
        (Operator::Yank, "y") => vim_core::Command::StartYank,
        _ => vim_core::Command::Motion,
      };
      self.transition_vim(command);
      self.vim_apply_operator(operator, input);
      return true;
    }
    let command = match input {
      "i" | "a" | "A" | "I" | "o" | "O" | "/" | "!" => vim_core::Command::InsertCommand,
      "d" => vim_core::Command::StartDelete,
      "y" => vim_core::Command::StartYank,
      "h" | "l" | "j" | "k" | "w" | "e" | "b" | "0" | "$" | "G" | "x" | "X" | "D" | "Y" | "p"
      | "u" | "ctrl+r" | "backspace" | "left" | "right" | "up" | "down" => {
        vim_core::Command::Motion
      }
      key if key.chars().count() == 1 => vim_core::Command::Motion,
      _ => return false,
    };
    if command == vim_core::Command::StartDelete || command == vim_core::Command::StartYank {
      self.transition_vim(command);
      return true;
    }
    match input {
      "i" => {}
      "a" => {
        if self.cursor_col < self.lines[self.cursor_line].chars().count() {
          self.move_right();
        }
      }
      "A" => self.move_to_line_end(),
      "I" => self.move_to_line_start(),
      "o" => {
        self.move_to_line_end();
        self.add_new_line();
      }
      "O" => {
        self.push_undo_snapshot();
        self.lines.insert(self.cursor_line, String::new());
        self.set_cursor_col(0);
        self.emit(EditorEvent::Changed(self.get_text()));
        self.refresh_autocomplete_after_edit(true);
      }
      "h" => self.move_left(),
      "l" => self.move_right(),
      "j" => self.move_vertical(1),
      "k" => self.move_vertical(-1),
      "w" | "e" => self.move_word_forwards(),
      "b" => self.move_word_backwards(),
      "0" => self.move_to_line_start(),
      "$" => self.move_to_line_end(),
      "G" => self.move_to_doc_end(),
      "x" => {
        if self.cursor_col < self.lines[self.cursor_line].chars().count() {
          self.handle_forward_delete();
          self.vim_clamp_cursor();
        }
      }
      "X" => {
        if self.cursor_col > self.line_start_col(self.cursor_line) {
          self.handle_backspace();
        }
      }
      "D" => self.delete_to_end_of_line(),
      "Y" => self.vim_yank_line(),
      "p" => self.vim_paste_after(),
      "u" => self.undo(),
      "ctrl+r" => self.redo(),
      "/" => self.insert_text_at_cursor("/"),
      "!" => self.insert_text_at_cursor("!"),
      "backspace" => self.move_left(),
      "left" => self.move_left(),
      "right" => self.move_right(),
      "up" => self.move_vertical(-1),
      "down" => self.move_vertical(1),
      key if key.chars().count() == 1 => {}
      _ => return false,
    }
    self.transition_vim(command)
  }

  pub(crate) fn vim_after_submit(&mut self) {
    if self.vim.enabled {
      self.transition_vim(vim_core::Command::Escape);
    }
  }

  fn vim_clamp_cursor(&mut self) {
    let len = self.lines[self.cursor_line].chars().count();
    if len == 0 {
      self.set_cursor_col(0);
    } else if self.cursor_col >= len {
      self.set_cursor_col(len - 1);
    }
  }

  fn vim_yank_line(&mut self) {
    let line = self.lines[self.cursor_line].clone();
    self.kill_ring.push(&format!("{line}\n"), false, false);
    self.last_action = None;
  }

  fn vim_paste_after(&mut self) {
    let Some(text) = self.kill_ring.peek().map(str::to_string) else {
      return;
    };
    if self.cursor_col < self.lines[self.cursor_line].chars().count() {
      self.move_right();
    }
    self.insert_text_at_cursor(&text);
    self.vim_clamp_cursor();
  }

  fn vim_delete_line(&mut self) {
    self.push_undo_snapshot();
    self.history_index = -1;
    self.cancel_autocomplete();
    let removed = self.lines.remove(self.cursor_line);
    if self.lines.is_empty() {
      self.lines.push(String::new());
    }
    if self.cursor_line >= self.lines.len() {
      self.cursor_line = self.lines.len() - 1;
    }
    self.set_cursor_col(0);
    self.kill_ring.push(&format!("{removed}\n"), false, false);
    self.last_action = Some(LastAction::Kill);
    self.emit(EditorEvent::Changed(self.get_text()));
    self.refresh_autocomplete_after_edit(true);
  }

  fn vim_apply_operator(&mut self, operator: Operator, motion: &str) {
    if operator == Operator::Delete && motion == "d" {
      self.vim_delete_line();
      return;
    }
    if operator == Operator::Yank && motion == "y" {
      self.vim_yank_line();
      return;
    }
    let before = self.get_text();
    let anchor = (self.cursor_line, self.cursor_col);
    self.selection_anchor = Some(anchor);
    match motion {
      "h" => self.move_left(),
      "l" => self.move_right(),
      "j" => self.move_vertical(1),
      "k" => self.move_vertical(-1),
      "w" | "e" => self.move_word_forwards(),
      "b" => self.move_word_backwards(),
      "0" => self.move_to_line_start(),
      "$" => self.move_to_line_end(),
      _ => {
        self.selection_anchor = None;
        return;
      }
    }
    if self.selection_range().is_some() {
      match operator {
        Operator::Delete => {
          let _ = self.cut_selection();
        }
        Operator::Yank => {
          let _ = self.copy_selection();
        }
      }
    }
    self.selection_anchor = None;
    if operator == Operator::Delete && self.get_text() != before {
      self.vim_clamp_cursor();
    }
  }
}

#[cfg(test)]
mod tests {
  use super::super::Editor;

  #[test]
  fn vim_normal_and_insert_dispatch_through_editor_input() {
    let mut editor = Editor::prompt();
    editor.set_vim_enabled(true);
    assert_eq!(editor.vim_mode_label(), Some("Normal"));
    editor.set_text("two words");
    editor.handle_input("0");
    editor.handle_input("x");
    assert_eq!(editor.get_text(), "wo words");
    editor.handle_input("i");
    assert_eq!(editor.vim_mode_label(), Some("Insert"));
    editor.handle_input("X");
    assert_eq!(editor.get_text(), "Xwo words");
    editor.handle_input("escape");
    assert_eq!(editor.vim_mode_label(), Some("Normal"));
    editor.handle_input("0");
    editor.handle_input("d");
    editor.handle_input("d");
    assert_eq!(editor.get_text(), "");
    editor.handle_input("i");
    editor.handle_input("a");
    editor.handle_input("b");
    editor.handle_input("escape");
    editor.toggle_vim_mode();
    assert_eq!(editor.vim_mode_label(), None);
  }

  #[test]
  fn vim_lines_yank_and_paste_keep_editor_state_consistent() {
    let mut editor = Editor::prompt();
    editor.set_vim_enabled(true);
    editor.set_text("alpha\nbeta");
    editor.handle_input("0");
    editor.handle_input("y");
    editor.handle_input("y");
    editor.handle_input("p");
    assert!(editor.get_text().contains("alpha"));
    editor.handle_input("escape");
    editor.handle_input("g");
    assert_eq!(editor.vim_mode_label(), Some("Normal"));
  }
}
