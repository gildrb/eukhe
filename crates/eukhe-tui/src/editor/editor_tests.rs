use super::*;

fn ed() -> Editor {
  Editor::new()
}

#[test]
fn typing_and_backspace() {
  let mut e = ed();
  e.handle_input("h");
  e.handle_input("i");
  assert_eq!(e.get_text(), "hi");
  e.handle_input("backspace");
  assert_eq!(e.get_text(), "h");
  e.handle_input("left");
  e.handle_input("backspace");
  // At column 0 of the first line backspace is a no-op (TS parity).
  assert_eq!(e.get_text(), "h");
}

#[test]
fn newline_and_submit() {
  let mut e = ed();
  e.handle_input("a");
  e.handle_input("shift+enter");
  assert_eq!(e.get_lines(), vec!["a", ""]);
  e.handle_input("b");
  e.handle_input("enter");
  let events = e.take_events();
  let submitted = events
    .iter()
    .find_map(|ev| {
      if let EditorEvent::Submitted(t) = ev {
        Some(t.clone())
      } else {
        None
      }
    })
    .expect("submit event");
  assert_eq!(submitted, "a\nb");
  assert_eq!(e.get_text(), "");
}

#[test]
fn paste_decodes_reencoded_ctrl_bytes() {
  let mut e = ed();
  e.handle_paste("alpha\x1b[106;5ubeta");
  assert_eq!(e.get_text(), "alpha\nbeta");
  assert_eq!(e.get_lines(), vec!["alpha", "beta"]);
}

#[test]
fn undo_coalescing() {
  let mut e = ed();
  for c in ["h", "e", "l", "l", "o"] {
    e.handle_input(c);
  }
  e.handle_input("ctrl+-");
  assert_eq!(e.get_text(), "");
}

#[test]
fn picker_argument_context_reports_command_and_partial() {
  let mut e = ed();
  // The argument position at the prompt start: command + partial.
  e.set_text("/model gp");
  assert_eq!(
    e.picker_argument_context(),
    Some(("model".to_string(), "gp".to_string()))
  );
  e.set_text("/mcp lin ");
  assert_eq!(
    e.picker_argument_context(),
    Some(("mcp".to_string(), "lin ".to_string()))
  );
  // The command-name position is not an argument context.
  e.set_text("/model");
  assert_eq!(e.picker_argument_context(), None);
  // A plain token is no context at all.
  e.set_text("hello there");
  assert_eq!(e.picker_argument_context(), None);
  // Other commands report their names; the caller picks the
  // picker-backed ones.
  e.set_text("/export ht");
  assert_eq!(
    e.picker_argument_context(),
    Some(("export".to_string(), "ht".to_string()))
  );
}

#[test]
fn deleting_to_an_empty_prompt_clears_the_parked_request() {
  let mut e = ed();
  e.handle_input(".");
  e.handle_input("/");
  e.handle_input("tab");
  assert!(e.pending_autocomplete.is_some(), "the request parks");
  e.handle_input("backspace");
  e.handle_input("backspace");
  assert_eq!(e.get_text(), "");
  assert!(
    e.pending_autocomplete.is_none(),
    "the parked request cancels"
  );
  e.materialize_autocomplete();
  assert!(
    e.autocomplete_state().is_none(),
    "no dropdown materializes on the emptied prompt"
  );
}

/// The session's Esc guard treats the parked-request window (Tab
/// queued a request the host loop materializes at the next idle
/// tick) as an open menu: no dropdown is visible yet, so
/// `has_pending_autocomplete` is what the guard tests, and a cancel
/// there must stop the request from ever opening.
#[test]
fn cancel_clears_a_parked_request_before_it_opens() {
  let mut e = ed();
  e.handle_input(".");
  e.handle_input("/");
  e.handle_input("tab");
  assert!(
    !e.is_showing_autocomplete(),
    "the dropdown is not visible before the idle tick"
  );
  assert!(e.has_pending_autocomplete(), "the request is parked");
  e.cancel_autocomplete();
  assert!(!e.has_pending_autocomplete());
  e.materialize_autocomplete();
  assert!(
    e.autocomplete_state().is_none(),
    "the cancelled request never opens"
  );
}

#[test]
fn picker_argument_context_requires_the_cursor_at_the_argument_end() {
  let mut e = ed();
  e.set_text("/model gp");
  assert_eq!(
    e.picker_argument_context(),
    Some(("model".to_string(), "gp".to_string()))
  );
  e.handle_input("left");
  assert_eq!(e.picker_argument_context(), None);
  // Whitespace after the cursor still counts as the argument end.
  e.set_text("/mcp lin ");
  assert_eq!(
    e.picker_argument_context(),
    Some(("mcp".to_string(), "lin ".to_string()))
  );
}

/// Applying from the picker clears the editor (the command is
/// fulfilled), so draft text on a later line must stop the Tab
/// interception: opening the picker there would silently discard the
/// draft on apply. Whitespace-only later lines do not block it.
#[test]
fn picker_argument_context_rejects_later_draft_lines() {
  let mut e = ed();
  e.set_text("/model gp\ndraft reply");
  e.handle_input("up");
  assert_eq!(e.get_cursor(), (0, 9));
  assert_eq!(
    e.picker_argument_context(),
    None,
    "a later draft line must not be discarded by a picker apply"
  );
  e.set_text("/model gp\n   ");
  e.handle_input("up");
  e.handle_input("end");
  assert_eq!(e.get_cursor(), (0, 9));
  assert_eq!(
    e.picker_argument_context(),
    Some(("model".to_string(), "gp".to_string())),
    "whitespace-only later lines keep the interception"
  );
}

#[test]
fn tab_on_an_empty_prompt_is_a_noop() {
  let mut e = ed();
  e.handle_input("tab");
  e.materialize_autocomplete();
  assert!(!e.is_showing_autocomplete(), "no dropdown on empty Tab");
  // Whitespace-only prompts are the same empty prompt.
  e.handle_input(" ");
  e.handle_input(" ");
  e.handle_input("tab");
  e.materialize_autocomplete();
  assert!(!e.is_showing_autocomplete(), "no dropdown on blank Tab");
  // A typed token still completes on Tab (the slash-name context).
  e.set_text("/mo");
  e.handle_input("tab");
  e.materialize_autocomplete();
  assert!(
    e.is_showing_autocomplete(),
    "typed slash context still opens on Tab"
  );
}

#[test]
fn history_navigation() {
  let mut e = ed();
  e.add_to_history("first prompt");
  e.add_to_history("second prompt");
  e.handle_input("up");
  assert_eq!(e.get_text(), "second prompt");
  assert!(e.is_history_navigation_active());
  e.handle_input("up");
  assert_eq!(e.get_text(), "first prompt");
  e.handle_input("down");
  assert_eq!(e.get_text(), "second prompt");
  e.handle_input("down");
  assert_eq!(e.get_text(), "");
  assert!(!e.is_history_navigation_active());
}

/// TS `CustomEditor.isCursorAtEnd`: the move-below-prompt hook fires
/// only from the last logical line's end -- the common just-typed
/// position (and the empty prompt), never mid-line or above the last
/// line.
#[test]
fn is_cursor_at_end_tracks_the_last_lines_end() {
  // The empty prompt is at the end (col 0 of the empty last line).
  let mut e = ed();
  assert!(e.is_cursor_at_end());
  // Mid-line on the only line: not at the end.
  e.set_text("hello");
  e.handle_input("left");
  assert!(!e.is_cursor_at_end());
  // Back to the line end: at the end again.
  e.handle_input("right");
  assert!(e.is_cursor_at_end());
  // The end of a non-last line: not at the end.
  e.set_text("a\nb");
  assert_eq!(e.get_cursor(), (1, 1));
  e.handle_input("up");
  assert_eq!(e.get_cursor(), (0, 1));
  assert!(!e.is_cursor_at_end());
  e.handle_input("home");
  assert_eq!(e.get_cursor(), (0, 0));
  assert!(!e.is_cursor_at_end());
  e.handle_input("end");
  assert_eq!(e.get_cursor(), (0, 1));
  assert!(!e.is_cursor_at_end());
  // The last line's end: at the end.
  e.handle_input("down");
  assert_eq!(e.get_cursor(), (1, 1));
  assert!(e.is_cursor_at_end());
}

#[test]
fn large_paste_marker() {
  let mut e = ed();
  let big = (0..15)
    .map(|i| format!("line {i}"))
    .collect::<Vec<_>>()
    .join("\n");
  let d = e.handle_paste(&big);
  assert!(matches!(d, PasteDisposition::Marker { id: 1 }));
  assert_eq!(e.get_text(), "[paste #1 +15 lines]");
  assert_eq!(e.get_expanded_text(), big);
}

#[test]
fn small_paste_inline() {
  let mut e = ed();
  e.handle_paste("one\ntwo");
  assert_eq!(e.get_text(), "one\ntwo");
}

/// One paste is one undo unit (TS `handlePaste` pushes a single undo
/// snapshot before inserting): one undo removes the whole paste -- the
/// collapsed marker AND the stored content -- never a fragment.
#[test]
fn undo_removes_a_whole_paste_in_one_step() {
  let mut e = ed();
  e.handle_input("x");
  let big = (0..15)
    .map(|i| format!("line {i}"))
    .collect::<Vec<_>>()
    .join("\n");
  assert!(matches!(
    e.handle_paste(&big),
    PasteDisposition::Marker { .. }
  ));
  assert_eq!(e.get_text(), "x[paste #1 +15 lines]");
  e.handle_input("ctrl+-");
  assert_eq!(e.get_text(), "x", "one undo removed the whole paste");
  // The same holds for a small inline paste: one undo, whole text.
  e.handle_paste("one\ntwo");
  assert_eq!(e.get_text(), "xone\ntwo");
  e.handle_input("ctrl+-");
  assert_eq!(e.get_text(), "x");
}

#[test]
fn backslash_enter_newline() {
  let mut e = ed();
  e.handle_input("a");
  e.handle_input("\\");
  e.handle_input("enter");
  assert_eq!(e.get_lines(), vec!["a", ""]);
}

/// The hidden bang prefix (TS `getHiddenTextPrefixLength`): the prompt
/// renders it in place, Home lands after it, and the cursor cannot
/// step or word-skip into it.
#[test]
fn the_bang_prefix_is_hidden_and_protected() {
  let mut e = ed();
  e.set_text("!echo hi");
  assert_eq!(e.bash_prompt_prefix(), Some("! "));
  assert_eq!(e.line_start_col(0), 1);
  assert_eq!(e.line_start_col(1), 0, "later lines have no prefix");
  e.handle_input("home");
  assert_eq!(e.get_cursor(), (0, 1), "Home lands after the prefix");
  e.handle_input("left");
  assert_eq!(e.get_cursor(), (0, 1), "left cannot cross into the prefix");
  e.handle_input("right");
  e.handle_input("alt+b");
  assert_eq!(e.get_cursor(), (0, 1), "word-back stops at the prefix");
  e.handle_input("ctrl+u");
  assert_eq!(
    e.get_text(),
    "!echo hi",
    "kill-to-start keeps the prefix and the text behind the cursor"
  );
}

/// Backspacing the line down to its bare prefix clears the prompt (TS
/// `handleBackspace`'s `lineStartCol` branch): the bang prefix
/// included, so the editor returns to the plain `> ` prompt.
#[test]
fn backspacing_the_bare_prefix_clears_the_prompt() {
  let mut e = ed();
  e.set_text("!x");
  e.handle_input("backspace");
  assert_eq!(e.get_text(), "!", "the body deleted, the prefix kept");
  assert_eq!(e.get_cursor(), (0, 1));
  e.handle_input("backspace");
  assert_eq!(e.get_text(), "", "backspacing the bare prefix clears it");
  assert_eq!(e.bash_prompt_prefix(), None);
}

/// The `!!` prefix hides two characters and the prompt width grows to
/// three (the layout wraps the display line, not the raw one).
#[test]
fn the_double_bang_prefix_hides_two_characters() {
  let mut e = ed();
  e.set_text("!!echo hi");
  assert_eq!(e.bash_prompt_prefix(), Some("!! "));
  assert_eq!(e.line_start_col(0), 2);
  let layout = e.layout_text(20);
  assert_eq!(layout[0].text, "echo hi", "the raw prefix stays hidden");
  assert_eq!(layout[0].source_start, 2);
}

// ---- redo / doc motion / transpose (prompt-editor-keybinds) ---------

/// Undo then redo round-trips a typed word.
#[test]
fn redo_restores_an_undone_edit() {
  let mut e = ed();
  for c in "hello".chars() {
    e.handle_input(&c.to_string());
  }
  e.handle_input("ctrl+-");
  assert_eq!(e.get_text(), "");
  e.handle_input("ctrl+shift+z");
  assert_eq!(e.get_text(), "hello");
}

/// A paste undo then redo: undo removes the whole paste, redo restores
/// it (the operator's paste->undo->redo family).
#[test]
fn redo_restores_an_undone_paste() {
  let mut e = ed();
  e.set_text("draft ");
  e.handle_paste("pasted");
  assert_eq!(e.get_text(), "draft pasted");
  e.handle_input("ctrl+-");
  assert_eq!(e.get_text(), "draft ");
  e.handle_input("ctrl+shift+z");
  assert_eq!(e.get_text(), "draft pasted");
  // The mac Cmd keys arrive as the super modifier: the same family.
  e.handle_input("super+z");
  assert_eq!(e.get_text(), "draft ");
  e.handle_input("super+shift+z");
  assert_eq!(e.get_text(), "draft pasted");
}

/// Any new edit clears the redo history.
#[test]
fn a_new_edit_clears_the_redo_stack() {
  let mut e = ed();
  for c in "ab".chars() {
    e.handle_input(&c.to_string());
  }
  e.handle_input("ctrl+-");
  assert_eq!(e.get_text(), "");
  e.handle_input("c");
  e.handle_input("ctrl+shift+z");
  // The redo stack is empty: the redo press did nothing.
  assert_eq!(e.get_text(), "c");
}

/// Ctrl+Home / Ctrl+End jump to the buffer edges; the mac
/// super+up/down aliases land the same way.
#[test]
fn doc_motions_reach_the_buffer_edges() {
  let mut e = ed();
  e.set_text("alpha\nbeta\ngamma");
  e.handle_input("ctrl+end");
  assert_eq!(e.get_cursor(), (2, 5));
  e.handle_input("ctrl+home");
  assert_eq!(e.get_cursor(), (0, 0));
  e.handle_input("super+down");
  assert_eq!(e.get_cursor(), (2, 5));
  e.handle_input("super+up");
  assert_eq!(e.get_cursor(), (0, 0));
}

/// Ctrl+Up / Ctrl+Down move one blank-line-separated paragraph.
#[test]
fn paragraph_motions_skip_blank_lines() {
  let mut e = ed();
  e.set_text("p1 line one\np1 line two\n\np2 line one\np2 line two");
  // From inside paragraph 1: up lands at its start, down at its end.
  e.set_cursor_for_tests(1, 11);
  e.handle_input("ctrl+up");
  assert_eq!(e.get_cursor(), (0, 0));
  e.handle_input("ctrl+down");
  assert_eq!(e.get_cursor(), (1, 11));
  e.handle_input("ctrl+down");
  assert_eq!(e.get_cursor(), (4, 11));
  e.handle_input("ctrl+up");
  assert_eq!(e.get_cursor(), (3, 0));
  e.handle_input("ctrl+up");
  assert_eq!(e.get_cursor(), (0, 0));
}

/// Ctrl+T transposes the characters around the cursor, readline-style.
#[test]
fn transpose_swaps_around_the_cursor() {
  let mut e = ed();
  e.set_text("abdc");
  // Cursor between the d/c typo: the pair swaps.
  e.set_cursor_for_tests(0, 3);
  e.handle_input("ctrl+t");
  assert_eq!(e.get_text(), "abcd");
  assert_eq!(e.get_cursor(), (0, 4));
  // At the line end, the last two swap (readline's behavior).
  e.set_cursor_for_tests(0, 4);
  e.handle_input("ctrl+t");
  assert_eq!(e.get_text(), "abdc");
  // Undo restores the previous state in one press.
  e.handle_input("ctrl+-");
  assert_eq!(e.get_text(), "abcd");
}
