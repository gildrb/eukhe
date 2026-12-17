//! The `/hotkeys` guide (TS `getHotkeysGuide` in
//! `modes/interactive/interactive-mode.ts`): the full keyboard-shortcut
//! reference rendered from the EFFECTIVE bindings, so user
//! `binds.cfg` binds show their keys in the guide.

use crate::keybindings::KeybindingsManager;
use std::fmt::Write;

/// The `/hotkeys` reference. Keys render from the effective binding set;
/// a disabled binding (an empty user override) omits its conditional row,
/// like TS (`${interrupt ? ...}`).
#[must_use]
pub fn hotkeys_guide(kb: &KeybindingsManager) -> String {
    let cursor_up = kb.key_text("tui.editor.cursorUp");
    let cursor_down = kb.key_text("tui.editor.cursorDown");
    let cursor_left = kb.key_text("tui.editor.cursorLeft");
    let cursor_right = kb.key_text("tui.editor.cursorRight");
    let cursor_word_left = kb.key_text("tui.editor.cursorWordLeft");
    let cursor_word_right = kb.key_text("tui.editor.cursorWordRight");
    let cursor_line_start = kb.key_text("tui.editor.cursorLineStart");
    let cursor_line_end = kb.key_text("tui.editor.cursorLineEnd");
    let jump_forward = kb.key_text("tui.editor.jumpForward");
    let jump_backward = kb.key_text("tui.editor.jumpBackward");
    let page_up = kb.key_text("tui.editor.pageUp");
    let page_down = kb.key_text("tui.editor.pageDown");
    let submit = kb.key_text("tui.input.submit");
    let new_line = kb.key_text("tui.input.newLine");
    let delete_word_backward = kb.key_text("tui.editor.deleteWordBackward");
    let delete_word_forward = kb.key_text("tui.editor.deleteWordForward");
    let delete_to_line_start = kb.key_text("tui.editor.deleteToLineStart");
    let delete_to_line_end = kb.key_text("tui.editor.deleteToLineEnd");
    let yank = kb.key_text("tui.editor.yank");
    let yank_pop = kb.key_text("tui.editor.yankPop");
    let undo = kb.key_text("tui.editor.undo");
    let redo = kb.key_text("tui.editor.redo");
    let cursor_doc_start = kb.key_text("tui.editor.cursorDocStart");
    let cursor_doc_end = kb.key_text("tui.editor.cursorDocEnd");
    let cursor_paragraph_up = kb.key_text("tui.editor.cursorParagraphUp");
    let cursor_paragraph_down = kb.key_text("tui.editor.cursorParagraphDown");
    let select_all = kb.key_text("tui.editor.selectAll");
    let select_word_left = kb.key_text("tui.editor.selectWordLeft");
    let select_word_right = kb.key_text("tui.editor.selectWordRight");
    let select_line_start = kb.key_text("tui.editor.selectLineStart");
    let select_line_end = kb.key_text("tui.editor.selectLineEnd");
    let cut_selection = kb.key_text("tui.editor.cutSelection");
    let copy_selection = kb.key_text("tui.editor.copySelection");
    let transpose_chars = kb.key_text("tui.editor.transposeChars");
    let tab = kb.key_text("tui.input.tab");
    let clear = kb.key_text("app.clear");
    let clear_input = kb.key_text("app.input.clear");
    let interrupt = kb.key_text("app.interrupt");
    let exit = kb.key_text("app.exit");
    let select_model = kb.key_text("app.model.select");
    let cycle_model = kb.key_text("app.model.cycleForward");
    let cycle_model_back = kb.key_text("app.model.cycleBackward");
    let cycle_thinking = kb.key_text("app.thinking.cycleForward");
    let cycle_thinking_back = kb.key_text("app.thinking.cycleBackward");
    let expand_tools = kb.key_text("app.tools.expand");
    let focus_subagents = kb.key_text("app.subagents.focus");
    let external_editor = kb.key_text("app.editor.external");
    let prompt_stash = kb.key_text("app.prompt.stash");
    let follow_up = kb.key_text("app.message.followUp");
    let browse_queue = kb.key_text("app.message.navigateOlder");
    let reorder_queue = format!(
        "{} / {}",
        kb.key_text("app.message.moveEarlier"),
        kb.key_text("app.message.moveLater")
    );
    let paste_image = kb.key_text("app.clipboard.pasteImage");
    let suspend = kb.key_text("app.suspend");
    let select_paragraph_up = kb.key_text("tui.editor.selectParagraphUp");
    let select_paragraph_down = kb.key_text("tui.editor.selectParagraphDown");
    let select_doc_start = kb.key_text("tui.editor.selectDocStart");
    let select_doc_end = kb.key_text("tui.editor.selectDocEnd");
    let browse_queue_newer = kb.key_text("app.message.navigateNewer");
    let viewport_page_up = kb.key_text("tui.viewport.pageUp");
    let viewport_page_down = kb.key_text("tui.viewport.pageDown");
    let viewport_top = kb.key_text("tui.viewport.top");
    let viewport_bottom = kb.key_text("tui.viewport.bottom");

    let mut hotkeys = format!(
        r"
**Navigation**
| Key | Action |
|-----|--------|
| `{cursor_up}` / `{cursor_down}` / `{cursor_left}` / `{cursor_right}` | Move cursor / browse history (Up when empty) |
| `{cursor_word_left}` / `{cursor_word_right}` | Move by word |
| `{cursor_line_start}` | Start of line |
| `{cursor_line_end}` | End of line |
| `{cursor_doc_start}` / `{cursor_doc_end}` | Start / end of text |
| `{cursor_paragraph_up}` / `{cursor_paragraph_down}` | Move one paragraph |
| `{jump_forward}` | Jump forward to character |
| `{jump_backward}` | Jump backward to character |
| `{page_up}` / `{page_down}` | Scroll by page |

**Editing**
| Key | Action |
|-----|--------|
| `{submit}` | Send message |
| `{new_line}` | New line |
| `{delete_word_backward}` | Delete word backwards |
| `{delete_word_forward}` | Delete word forwards |
| `{delete_to_line_start}` | Delete to start of line |
| `{delete_to_line_end}` | Delete to end of line |
| `{yank}` | Paste the most-recently-deleted text |
| `{yank_pop}` | Cycle through the deleted text after pasting |
| `{undo}` | Undo |
| `{redo}` | Redo |
| `{transpose_chars}` | Swap the characters around the cursor |

**Selection**
| Key | Action |
|-----|--------|
| Shift+arrows | Select by character / line |
| `{select_word_left}` / `{select_word_right}` | Select by word |
| `{select_line_start}` / `{select_line_end}` | Select to line start / end |
| `{select_paragraph_up}` / `{select_paragraph_down}` | Select one paragraph |
| `{select_doc_start}` / `{select_doc_end}` | Select to start / end of text |
| `{select_all}` | Select all text |
| `{cut_selection}` | Cut selection |
| `{copy_selection}` | Copy selection |

**Other**
| Key | Action |
|-----|--------|
| `{tab}` | Path completion / accept autocomplete |
| `{clear_input}` | Clear input / cancel autocomplete |
| `{clear}` | Interrupt current operation (first) / exit (second) |
"
    );
    if !interrupt.is_empty() {
        let _ = writeln!(hotkeys, "| `{interrupt}` | Interrupt current operation |");
    }
    let _ = writeln!(
        hotkeys,
        r"| `{exit}` | Exit (when editor is empty) |
| `{suspend}` | Suspend to background |
| `{select_model}` | Open model selector |
| `{cycle_model}` / `{cycle_model_back}` | Next / previous scoped model (/scoped-models) |
| `{cycle_thinking}` / `{cycle_thinking_back}` | Next / previous thinking level |
| `{expand_tools}` | Cycle overview -> diffs -> all output |"
    );
    let _ = writeln!(
        hotkeys,
        r"| `{focus_subagents}` | Focus activity (left/right select group, Enter open) |
| `{external_editor}` | Edit message in external editor |
| `{prompt_stash}` | Stash or restore draft prompt |
| `{follow_up}` | Queue follow-up message |
| `{browse_queue}` / `{browse_queue_newer}` | Browse and edit queued messages |
| `{reorder_queue}` | Reorder the selected queued message |
| `{paste_image}` | Paste image from clipboard |
| `/` | Slash commands |

**Transcript (fullscreen mode)**
| Key | Action |
|-----|--------|
| `{viewport_page_up}` / `{viewport_page_down}` | Scroll transcript by page |
| `{viewport_top}` | Scroll to top |
| `{viewport_bottom}` | Scroll to bottom and follow output |
| mouse wheel | Scroll transcript |
| mouse drag | Select transcript text; release copies (double click: word, triple: row; Esc clears; Shift+drag: terminal selection) |"
    );
    hotkeys
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keybindings::HOST_ALT_LABEL;

    #[test]
    fn guide_renders_default_keys() {
        let kb = KeybindingsManager::new();
        let guide = hotkeys_guide(&kb);
        assert!(guide.contains("| `Ctrl+O` | Cycle overview"), "{guide}");
        assert!(
            guide.contains("| `Esc` | Clear input / cancel autocomplete |"),
            "{guide}"
        );
        // The interrupt row is conditional: no default binding, no row.
        assert!(!guide.contains("Interrupt current operation |"), "{guide}");
        // The `?` quick-shortcut overlay is removed (the operator's
        // 2026-09-26 directive): the guide keeps no reference to it.
        assert!(!guide.contains("quick shortcuts"), "{guide}");
        // The completeness audit's additions: the suspend binding and
        // the paragraph/doc selection pairs gained rows, and the queue
        // browse row names both of its keys.
        assert!(
            guide.contains("| `Ctrl+Z` | Suspend to background |"),
            "{guide}"
        );
        assert!(
            guide.contains("| `Shift+Ctrl+up` / `Shift+Ctrl+down` | Select one paragraph |"),
            "{guide}"
        );
        assert!(guide.contains("Select to start / end of text"), "{guide}");
        assert!(
            guide.contains(&format!(
                "| `{HOST_ALT_LABEL}+up` / `{HOST_ALT_LABEL}+down` | Browse and edit queued messages |"
            )),
            "{guide}"
        );
        assert!(
            guide.contains(&format!(
                "| `Shift+Tab` / `Shift+{HOST_ALT_LABEL}+Tab` | Next / previous thinking level |"
            )),
            "{guide}"
        );
        // The fullscreen transcript window's keys.
        assert!(
            guide.contains("| `PageUp` / `PageDown` | Scroll transcript by page |"),
            "{guide}"
        );
        assert!(guide.contains("| `Ctrl+Home` | Scroll to top |"), "{guide}");
        assert!(
            guide.contains("| `Ctrl+End` | Scroll to bottom and follow output |"),
            "{guide}"
        );
    }

    #[test]
    fn guide_renders_user_overrides() {
        let mut cfg = crate::keybindings::KeybindingsConfig::new();
        cfg.insert(
            "app.tools.expand".to_string(),
            vec!["ctrl+alt+x".to_string()],
        );
        let kb = KeybindingsManager::with_user_bindings(&cfg);
        let guide = hotkeys_guide(&kb);
        assert!(
            guide.contains(&format!("| `Ctrl+{HOST_ALT_LABEL}+X` | Cycle overview")),
            "{guide}"
        );
        assert!(!guide.contains("`Ctrl+O`"), "{guide}");
    }

    #[test]
    fn guide_renders_disabled_binding_with_empty_key_cell() {
        // TS renders the expandTools row unconditionally: a disabled
        // binding (an empty user override) keeps the row with an empty
        // key cell; only `app.interrupt` is conditional (its row omits
        // when unbound).
        let mut cfg = crate::keybindings::KeybindingsConfig::new();
        cfg.insert("app.tools.expand".to_string(), Vec::new());
        let kb = KeybindingsManager::with_user_bindings(&cfg);
        let guide = hotkeys_guide(&kb);
        assert!(guide.contains("| `` | Cycle overview"), "{guide}");
        // Key by key: macOS's `Ctrl+Option+]` holds `Ctrl+O` as a
        // substring, but no key cell holds the Ctrl+O key.
        assert!(
            guide
                .split(|c: char| c == '`' || c == '/' || c.is_whitespace())
                .all(|key| key != "Ctrl+O"),
            "{guide}"
        );
    }
}
