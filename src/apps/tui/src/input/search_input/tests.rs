use super::*;
use crate::input::keybindings::KeybindingsManager;

fn kb() -> KeybindingsManager {
  KeybindingsManager::new()
}

fn typed(text: &str) -> SearchInput {
  let mut input = SearchInput::new();
  for character in text.chars() {
    input.handle_key(&character.to_string(), &kb());
  }
  input
}

/// The `space` key id types a space: TS `Input.handleInput`'s
/// regular-character arm reads the RAW space byte (0x20, printable),
/// while this port receives TS's `space` key id, so the same printable
/// decode that maps it back feeds the value.
#[test]
fn the_space_key_id_types_a_space() {
  let mut input = typed("a");
  input.handle_key("space", &kb());
  input.handle_key("b", &kb());
  assert_eq!(input.value(), "a b");
  assert_eq!(input.cursor(), 3);
  // Backspace walks the typed characters back out, space included.
  input.handle_key("backspace", &kb());
  assert_eq!(input.value(), "a ");
  input.handle_key("backspace", &kb());
  assert_eq!(input.value(), "a");
}

/// A paste's control bytes never reach the value (the editor's
/// `handle_paste` filters them): an ESC/OSC sequence riding a
/// bracketed paste would otherwise be stored in the query and
/// re-emitted to the terminal on the next render of the field.
#[test]
fn paste_rejects_control_bytes() {
  let mut input = typed("a");
  input.paste("\u{1b}]8;;https://evil.example\u{7}b\u{7f}");
  assert_eq!(input.value(), "a]8;;https://evil.exampleb");
  assert!(!input.value().chars().any(char::is_control));
}

/// A control-only paste filters to nothing and changes nothing: no
/// empty undo step is pushed (the editor's `handle_paste` rule), so
/// the next undo still undoes the typing.
#[test]
fn a_control_only_paste_leaves_the_undo_stack_alone() {
  let mut input = typed("ab");
  input.paste("\u{1b}\u{7}");
  assert_eq!(input.value(), "ab");
  input.handle_key("ctrl+-", &kb());
  assert_eq!(input.value(), "", "undo removes the typing, not a no-op");
}

#[test]
fn typing_moves_the_cursor_and_backspace_deletes() {
  let mut input = typed("abc");
  assert_eq!(input.value(), "abc");
  assert_eq!(input.cursor(), 3);
  input.handle_key("backspace", &kb());
  assert_eq!(input.value(), "ab");
  assert_eq!(input.cursor(), 2);
  // Forward delete at the end is a no-op.
  input.handle_key("delete", &kb());
  assert_eq!(input.value(), "ab");
  input.handle_key("left", &kb());
  input.handle_key("delete", &kb());
  assert_eq!(input.value(), "a");
  assert_eq!(input.cursor(), 1);
}

#[test]
fn undo_restores_the_previous_snapshot() {
  // Word-typed continuations share one snapshot: undo rewinds the
  // whole word, then the whole line (TS `pushUndo` boundaries).
  let mut input = typed("model picker");
  input.handle_key("ctrl+-", &kb());
  assert_eq!(input.value(), "model");
  input.handle_key("ctrl+-", &kb());
  assert_eq!(input.value(), "");
}

#[test]
fn word_deletes_push_to_the_kill_ring_and_yank_pastes() {
  let mut input = typed("model picker");
  input.handle_key("ctrl+w", &kb());
  assert_eq!(input.value(), "model ");
  // Yank pastes the killed word back at the caret.
  input.handle_key("ctrl+y", &kb());
  assert_eq!(input.value(), "model picker");
}

#[test]
fn consecutive_kills_accumulate_into_one_ring_entry() {
  let mut input = typed("alpha beta gamma");
  // Two consecutive backward word kills accumulate: the second kill
  // prepends into the first entry (TS kill-ring `accumulate`).
  input.handle_key("ctrl+w", &kb());
  input.handle_key("ctrl+w", &kb());
  assert_eq!(input.value(), "alpha ");
  // A line kill still rides the same kill chain: the whole line
  // becomes one entry, so yank pastes it back in one piece.
  input.handle_key("ctrl+u", &kb());
  assert_eq!(input.value(), "");
  input.handle_key("ctrl+y", &kb());
  assert_eq!(input.value(), "alpha beta gamma");
  // One ring entry: yank-pop is a no-op.
  input.handle_key("alt+y", &kb());
  assert_eq!(input.value(), "alpha beta gamma");
}

#[test]
fn yank_pop_rotates_through_separate_kills() {
  // A caret move ends the kill chain, so the line kill below starts a
  // fresh entry the yank-pop can rotate to.
  let mut input = typed("alpha beta");
  input.handle_key("ctrl+w", &kb());
  assert_eq!(input.value(), "alpha ");
  input.handle_key("ctrl+a", &kb());
  input.handle_key("ctrl+k", &kb());
  assert_eq!(input.value(), "");
  // Yank pastes the newest entry (the line kill)...
  input.handle_key("ctrl+y", &kb());
  assert_eq!(input.value(), "alpha ");
  // ...yank-pop replaces it with the next-oldest (the word kill).
  input.handle_key("alt+y", &kb());
  assert_eq!(input.value(), "beta");
}

#[test]
fn delete_to_line_start_and_end() {
  let mut input = typed("one two three");
  input.handle_key("home", &kb());
  input.handle_key("ctrl+k", &kb());
  assert_eq!(input.value(), "");
  // Restore by yank to rebuild, then delete from the start.
  let mut input = typed("one two three");
  input.handle_key("ctrl+u", &kb());
  assert_eq!(input.value(), "");
  input.handle_key("ctrl+y", &kb());
  assert_eq!(input.value(), "one two three");
}

#[test]
fn cursor_word_walks_stop_at_boundaries() {
  // Punctuation is its own word class (TS `isPunctuationChar`):
  // `mock-1` walks to the hyphen, not past it.
  let mut input = typed("mock-1 picker");
  input.handle_key("ctrl+a", &kb());
  input.handle_key("alt+f", &kb());
  assert_eq!(input.cursor(), 4);
  input.handle_key("alt+b", &kb());
  assert_eq!(input.cursor(), 0);
  input.handle_key("ctrl+e", &kb());
  assert_eq!(input.cursor(), 13);
}

#[test]
fn set_value_keeps_the_cursor_inside_the_value() {
  let mut input = SearchInput::new();
  input.set_value("mock");
  assert_eq!(input.value(), "mock");
  assert_eq!(input.cursor(), 0);
}

/// A prefill from a typed partial (`/model gp` + Tab) continues where
/// the user stopped: the caret sits at the end, typing extends the
/// filter, and Backspace deletes the tail -- unlike `set_value`, which
/// leaves the caret at its old column (0 on a fresh input).
#[test]
fn prefill_places_the_caret_at_the_end() {
  let mut input = SearchInput::new();
  input.prefill("gp");
  assert_eq!(input.value(), "gp");
  assert_eq!(input.cursor(), 2);
  input.handle_key("t", &kb());
  assert_eq!(input.value(), "gpt");
  assert_eq!(input.cursor(), 3);
  input.handle_key("backspace", &kb());
  assert_eq!(input.value(), "gp");
}

#[test]
fn paste_strips_newlines_and_expands_tabs() {
  let mut input = typed("mo");
  input.paste("ck\t1\n2");
  assert_eq!(input.value(), "mock    12");
}

/// Grapheme-model parity (TS `Input`, components/input.ts:18): the
/// cursor, deletion, and word motion operate on whole grapheme
/// clusters, never single chars of a multi-char cluster.
#[test]
fn backspace_deletes_whole_grapheme_clusters() {
  // e + combining acute is one cluster: one backspace removes both.
  let mut input = typed("cafe\u{301}");
  assert_eq!(input.value(), "cafe\u{301}");
  input.handle_key("backspace", &kb());
  assert_eq!(input.value(), "caf");
  // A ZWJ family emoji is one cluster of 7 chars.
  let mut emoji = typed("\u{1f468}\u{200d}\u{1f469}\u{200d}\u{1f467}\u{200d}\u{1f466}x");
  emoji.handle_key("backspace", &kb());
  assert_eq!(
    emoji.value(),
    "\u{1f468}\u{200d}\u{1f469}\u{200d}\u{1f467}\u{200d}\u{1f466}"
  );
  emoji.handle_key("backspace", &kb());
  assert_eq!(emoji.value(), "");
}

#[test]
fn forward_delete_removes_whole_clusters() {
  let mut input = SearchInput::new();
  input.set_value("a\u{301}b");
  input.handle_key("home", &kb());
  input.handle_key("delete", &kb());
  assert_eq!(input.value(), "b");
}

#[test]
fn cursor_motion_steps_whole_clusters() {
  let mut input = SearchInput::new();
  input.set_value("ab\u{1f600}cd");
  input.handle_key("end", &kb());
  assert_eq!(input.cursor(), input.value().chars().count());
  // Left over the astral emoji (one char, one grapheme), then 'c'.
  input.handle_key("left", &kb());
  input.handle_key("left", &kb());
  assert_eq!(input.cursor(), 3);
  input.handle_key("right", &kb());
  assert_eq!(input.cursor(), 4);
}

#[test]
fn word_motion_walks_graphemes() {
  let mut input = SearchInput::new();
  input.set_value("wo\u{301}rd\u{1f600}  next");
  input.handle_key("home", &kb());
  // Word-right stops before the trailing spaces (TS moveWordForwards
  // only skips LEADING whitespace).
  input.handle_key("ctrl+right", &kb());
  assert_eq!(
    input
      .value()
      .chars()
      .take(input.cursor())
      .collect::<String>(),
    "wo\u{301}rd\u{1f600}"
  );
  input.handle_key("ctrl+right", &kb());
  assert_eq!(
    input
      .value()
      .chars()
      .take(input.cursor())
      .collect::<String>(),
    "wo\u{301}rd\u{1f600}  next"
  );
  // Word-left lands on the start of "next" (leading spaces skipped by
  // the next move), then walks the whole word run to the start.
  input.handle_key("ctrl+left", &kb());
  assert_eq!(
    input
      .value()
      .chars()
      .skip(input.cursor())
      .collect::<String>(),
    "next"
  );
  input.handle_key("ctrl+left", &kb());
  assert_eq!(input.cursor(), 0);
}

#[test]
fn word_delete_kills_whole_clusters() {
  let mut input = SearchInput::new();
  input.set_value("cafe\u{301} done");
  input.handle_key("end", &kb());
  input.handle_key("ctrl+w", &kb());
  assert_eq!(input.value(), "cafe\u{301} ");
  // The killed text is one kill-ring entry (the whole cluster run).
  input.handle_key("ctrl+y", &kb());
  assert_eq!(input.value(), "cafe\u{301} done");
}

#[test]
fn word_back_classifies_the_grapheme_at_the_cursor() {
  let mut input = typed("abc!");
  input.handle_key("ctrl+left", &kb());
  assert_eq!(input.cursor(), 3);
  input.handle_key("ctrl+left", &kb());
  assert_eq!(input.cursor(), 0);

  // A punctuation run is one word class: both "!" go at once.
  let mut bangs = typed("abc!!");
  bangs.handle_key("ctrl+w", &kb());
  assert_eq!(bangs.value(), "abc");
  assert_eq!(bangs.cursor(), 3);
  bangs.handle_key("ctrl+w", &kb());
  assert_eq!(bangs.value(), "");
  assert_eq!(bangs.cursor(), 0);

  // The whitespace run before a word is skipped only up to the word.
  let mut spaced = typed("   x");
  spaced.handle_key("ctrl+left", &kb());
  assert_eq!(spaced.cursor(), 3);

  // A wide ZWJ family cluster is one grapheme of the word run.
  let mut emoji = typed("ab\u{1f468}\u{200d}\u{1f469}\u{200d}\u{1f467}");
  emoji.handle_key("ctrl+left", &kb());
  assert_eq!(emoji.cursor(), 0);
}

#[test]
fn mid_cluster_cursor_walks_the_before_cursor_slice() {
  let mut input = SearchInput::new();
  input.paste("\u{301}");
  input.handle_key("home", &kb());
  input.handle_key("e", &kb());
  assert_eq!(input.value(), "e\u{301}");
  assert_eq!(input.cursor(), 1);
  input.handle_key("backspace", &kb());
  assert_eq!(input.value(), "\u{301}");
  assert_eq!(input.cursor(), 0);

  let mut word = SearchInput::new();
  word.paste("\u{301}");
  word.handle_key("home", &kb());
  word.handle_key("e", &kb());
  word.handle_key("ctrl+w", &kb());
  assert_eq!(word.value(), "\u{301}");
  assert_eq!(word.cursor(), 0);
}
