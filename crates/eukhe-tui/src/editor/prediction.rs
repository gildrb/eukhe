//! Inline prose suggestions are never part of the editable text. Index submitted
//! prompts once, then look up just the current word's prefix on each edit.

use std::collections::{BTreeMap, HashMap};
use std::ops::Bound::{Excluded, Unbounded};
use unicode_properties::{GeneralCategoryGroup, UnicodeGeneralCategory};

use super::{Editor, MAX_HISTORY};

#[derive(Default)]
pub(super) struct Predictions {
    message: Option<String>,
    word: Option<String>,
    words: BTreeMap<String, Vec<Occurrence>>,
    prompt: usize,
}

/// The byte offset points into the original history entry. Numbering entries
/// from oldest to newest keeps these references stable as history advances.
#[derive(Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
struct Occurrence {
    prompt: usize,
    offset: usize,
}

#[derive(Default, PartialEq, Eq, PartialOrd, Ord)]
struct Rank {
    context: usize,
    in_draft: bool,
    frequency: usize,
    latest: Occurrence,
}

impl Editor {
    /// Enable inline prose in the chat composer, independently of command menus.
    pub fn enable_predictions(&mut self) {
        if self.predictions.is_some() {
            return;
        }
        let mut predictions = Predictions::default();
        for prompt in self.history.iter().rev() {
            predictions.remember(prompt, None);
        }
        self.predictions = Some(predictions);
        self.refresh_prediction();
    }

    /// Offer a follow-up for an empty prompt or the exact prefix already typed.
    pub fn set_prediction(&mut self, prediction: Option<String>) {
        if let Some(predictions) = &mut self.predictions {
            predictions.message = prediction.filter(|text| !text.contains('\n') && prose(text));
        }
    }

    /// Hide the visible suggestion, including any word it was covering. An
    /// edit may offer another word, but the dismissed follow-up stays gone.
    pub fn dismiss_prediction(&mut self) -> bool {
        let visible = self.prediction_hint().is_some();
        if let Some(predictions) = self.predictions.as_mut().filter(|_| visible) {
            predictions.message = None;
            predictions.word = None;
        }
        visible
    }

    pub(super) fn prediction_hint(&self) -> Option<&str> {
        let predictions = self.predictions.as_ref()?;
        if self.is_showing_autocomplete()
            || self.has_pending_autocomplete()
            || self.has_selection()
            || self.is_history_navigation_active()
            || !self.is_cursor_at_end()
        {
            return None;
        }
        if let ([line], Some(message)) = (self.lines.as_slice(), &predictions.message) {
            if let Some(suffix) = message.strip_prefix(line) {
                return (!suffix.is_empty()).then_some(suffix);
            }
        }
        predictions.word.as_deref()
    }

    pub(super) fn accept_prediction(&mut self) -> bool {
        let Some(suffix) = self.prediction_hint().map(str::to_owned) else {
            return false;
        };
        self.insert_text_at_cursor(&suffix);
        true
    }

    pub(super) fn refresh_prediction(&mut self) {
        if let Some(predictions) = &mut self.predictions {
            match self.lines.as_slice() {
                [line] => predictions.update(line, &self.history),
                lines => predictions.update(&lines.join("\n"), &self.history),
            }
        }
    }
}

impl Predictions {
    pub(super) fn remember(&mut self, prompt: &str, expired: Option<&str>) {
        self.prompt += 1;
        if let Some(old) = expired.filter(|old| prose(old)) {
            for (_, word) in words(old) {
                let key = word.to_lowercase();
                if let Some(hits) = self.words.get_mut(&key) {
                    hits.retain(|hit| self.prompt - hit.prompt < MAX_HISTORY);
                    if hits.is_empty() {
                        self.words.remove(&key);
                    }
                }
            }
        }
        if prose(prompt) {
            for (offset, word) in words(prompt) {
                let hit = Occurrence {
                    prompt: self.prompt,
                    offset,
                };
                self.words.entry(word.to_lowercase()).or_default().push(hit);
            }
        }
    }

    pub(super) fn update(&mut self, draft: &str, history: &[String]) {
        self.word = self.word_suffix(draft, history);
    }

    fn word_suffix(&self, draft: &str, history: &[String]) -> Option<String> {
        let typed = draft.rsplit([' ', '\n']).next()?;
        if typed.chars().nth(1).is_none() || !typed.chars().all(letter) || !prose(draft) {
            return None;
        }
        let folded = draft.to_lowercase();
        let prefix = folded.rsplit([' ', '\n']).next()?;
        let before = &folded[..folded.len() - prefix.len()];
        let mut scores = HashMap::<&str, Rank>::new();
        for (word, hits) in self.words.range::<str, _>((Excluded(prefix), Unbounded)) {
            if !word.starts_with(prefix) {
                break;
            }
            let score = scores.entry(word).or_default();
            for &hit in hits {
                let source = &history[self.prompt - hit.prompt];
                score.record(before, &source[..hit.offset], hit);
            }
        }
        for (offset, word) in words(before) {
            if word.len() > prefix.len() && word.starts_with(prefix) {
                let score = scores.entry(word).or_default();
                score.in_draft = true;
                let hit = Occurrence {
                    prompt: self.prompt + 1,
                    offset,
                };
                score.record(before, &before[..offset], hit);
            }
        }
        let (word, _) = scores.into_iter().max_by(|a, b| a.1.cmp(&b.1))?;
        let suffix = &word[prefix.len()..];
        Some(if typed.chars().all(char::is_uppercase) {
            suffix.to_uppercase()
        } else {
            suffix.to_owned()
        })
    }
}

impl Rank {
    fn record(&mut self, before: &str, source: &str, hit: Occurrence) {
        let context = before
            .split_whitespace()
            .rev()
            .zip(source.split_whitespace().rev())
            .take(2)
            .take_while(|(a, b)| a.chars().eq(b.chars().flat_map(char::to_lowercase)))
            .count();
        self.context = self.context.max(context);
        self.frequency += 1;
        self.latest = hit;
    }
}

fn letter(c: char) -> bool {
    c.is_alphabetic() || c.general_category_group() == GeneralCategoryGroup::Mark
}

/// Bound work even for expanded pastes. Only learn from prose as a whole:
/// splitting code, paths or credentials into words can expose their pieces.
fn prose(text: &str) -> bool {
    const SENSITIVE: &[&str] = &[
        "password",
        "passwd",
        "passphrase",
        "secret",
        "token",
        "key",
        "apikey",
        "bearer",
    ];
    text.len() <= 2048
        && text.trim_start().starts_with(char::is_alphabetic)
        && words(text).all(|(_, word)| {
            (!word.is_ascii() || word.len() <= 32)
                && word.chars().all(|c| letter(c) || matches!(c, '\'' | '’'))
                && !SENSITIVE
                    .iter()
                    .any(|label| word.eq_ignore_ascii_case(label))
        })
}

fn words(text: &str) -> impl Iterator<Item = (usize, &str)> {
    let mut offset = 0;
    text.split_inclusive([' ', '\n']).filter_map(move |part| {
        let start = offset;
        offset += part.len();
        let word = part.trim_end_matches([
            ' ', '\n', '.', ',', '?', '!', ':', ';', '…', '。', '，', '？', '！',
        ]);
        (!word.is_empty()).then_some((start, word))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::EditorEvent;

    fn chat() -> Editor {
        let mut editor = Editor::new();
        editor.enable_predictions();
        editor
    }

    #[test]
    fn empty_tab_accepts_without_a_menu_and_enter_submits_only_real_text() {
        let mut editor = chat();
        editor.set_prediction(Some("Continue".into()));
        editor.handle_input("tab");
        assert_eq!(editor.get_text(), "Continue");
        assert!(!editor.has_pending_autocomplete());
        editor.handle_input("ctrl+-");
        assert!(editor.is_empty());
        editor.handle_input("enter");
        assert!(matches!(
            editor.take_events().last(),
            Some(EditorEvent::Submitted(text)) if text.is_empty()
        ));
        assert_eq!(editor.ghost_hint(), None);
    }

    #[test]
    fn a_parked_lookup_and_a_slash_menu_take_precedence() {
        let mut editor = chat();
        editor.set_prediction(Some("Continue".into()));
        editor.set_text("Con");
        editor.request_autocomplete(false, false);
        assert_eq!(editor.ghost_hint(), None);
        assert!(!editor.dismiss_prediction());
        editor.cancel_autocomplete();
        assert_eq!(editor.ghost_hint().as_deref(), Some("tinue"));
        editor.handle_input("ctrl+-");
        editor.handle_input("/");
        editor.materialize_autocomplete();
        assert!(editor.is_showing_autocomplete());
        assert!(!editor.dismiss_prediction());
        editor.handle_input("escape");
        assert!(!editor.is_showing_autocomplete());
        assert_eq!(editor.get_text(), "/");
        editor.handle_input("backspace");
        assert_eq!(editor.ghost_hint().as_deref(), Some("Continue"));
    }

    #[test]
    fn follow_up_projects_only_an_exact_prefix_and_accepts_as_one_edit() {
        for key in ["tab", "right", "ctrl+f"] {
            let mut editor = chat();
            editor.set_prediction(Some("Run the tests".into()));
            assert_eq!(editor.ghost_hint().as_deref(), Some("Run the tests"));
            assert!(editor.is_empty());
            editor.handle_input("r");
            assert_eq!(editor.ghost_hint(), None);
            editor.handle_input("backspace");
            editor.handle_input("R");
            assert_eq!(editor.ghost_hint().as_deref(), Some("un the tests"));
            editor.take_events();
            editor.handle_input(key);
            assert!(matches!(
                editor.take_events().as_slice(),
                [EditorEvent::Changed(text)] if text == "Run the tests"
            ));
            assert_eq!(editor.ghost_hint(), None);
            editor.handle_input("ctrl+-");
            assert_eq!(editor.get_text(), "R");
            editor.handle_input("enter");
            assert!(matches!(
                editor.take_events().last(),
                Some(EditorEvent::Submitted(text)) if text == "R"
            ));
            assert_eq!(editor.ghost_hint(), None);
        }
    }

    #[test]
    fn cancel_dismisses_the_follow_up_and_the_word_under_it_without_editing() {
        let mut editor = chat();
        editor.add_to_history("runner");
        editor.set_text("run");
        editor.set_prediction(Some("run tests".into()));
        assert_eq!(editor.ghost_hint().as_deref(), Some(" tests"));
        editor.take_events();
        editor.handle_input("escape");
        assert_eq!(editor.ghost_hint(), None);
        assert!(!editor.dismiss_prediction());
        assert!(editor.take_events().is_empty());
        editor.handle_input("n");
        assert_eq!(editor.ghost_hint().as_deref(), Some("er"));
        assert!(editor.dismiss_prediction());
        assert_eq!(editor.get_text(), "runn");
        assert_eq!(editor.ghost_hint(), None);
    }

    #[test]
    fn selection_motion_and_history_keep_their_keys() {
        let mut editor = chat();
        editor.add_to_history("run");
        editor.set_prediction(Some("run tests".into()));
        editor.handle_input("up");
        assert_eq!(editor.ghost_hint(), None);
        editor.handle_input("right");
        assert_eq!(editor.get_text(), "run");
        editor.handle_input("down");
        assert_eq!(editor.ghost_hint().as_deref(), Some("run tests"));
        editor.set_text("run");
        editor.handle_input("left");
        assert_eq!(editor.ghost_hint(), None);
        editor.handle_input("shift+right");
        assert!(editor.has_selection());
        assert_eq!(editor.ghost_hint(), None);
        editor.handle_input("right");
        assert_eq!(editor.get_text(), "run");
        assert_eq!(editor.ghost_hint().as_deref(), Some(" tests"));
        editor.set_text("run\n");
        assert_eq!(editor.ghost_hint(), None);
    }

    #[test]
    fn words_use_context_then_draft_frequency_and_recency() {
        let mut editor = chat();
        for text in [
            "document the interface",
            "test the integration",
            "internet access",
            "use internet",
            "interiors",
        ] {
            editor.add_to_history(text);
        }
        assert_eq!(editor.ghost_hint(), None);
        for (text, rest) in [
            ("Document the int", "erface"),
            ("the int", "egration"),
            ("INT", "ERNET"),
            ("internal and Int", "ernal"),
            ("révision\nrév", "ision"),
        ] {
            editor.set_text(text);
            assert_eq!(editor.ghost_hint().as_deref(), Some(rest), "{text}");
            editor.handle_input("tab");
            assert_eq!(editor.get_text(), format!("{text}{rest}"));
            editor.handle_input("ctrl+-");
            assert_eq!(editor.get_text(), text);
        }
    }

    #[test]
    fn private_and_nonprose_text_neither_teaches_nor_requests_words() {
        let mut editor = chat();
        for text in [
            "/model cardinal",
            "!echo cardinal",
            "see @cardinal",
            "open src/cardinal",
            "use `cardinal`",
            "password: cardinal",
            "cardinal_123",
            "cardinal\u{1b}[m",
        ] {
            editor.add_to_history(text);
            editor.set_prediction(Some(text.into()));
            assert_eq!(editor.ghost_hint(), None, "{text}");
        }
        editor.set_text("car");
        assert_eq!(editor.ghost_hint(), None);
        editor.add_to_history("cardinal");
        assert_eq!(editor.ghost_hint().as_deref(), Some("dinal"));
        for text in [
            "/compact car",
            "!echo car",
            "@car",
            "src/car",
            "let x = car",
        ] {
            editor.set_text(text);
            assert_eq!(editor.ghost_hint(), None, "{text}");
        }
    }

    #[test]
    fn opt_in_replays_only_retained_history_and_resets_clear_suggestions() {
        let mut editor = Editor::new();
        editor.add_to_history("retained");
        editor.set_text("ret");
        assert_eq!(editor.ghost_hint(), None);
        editor.enable_predictions();
        assert_eq!(editor.ghost_hint().as_deref(), Some("ained"));
        for index in 0..MAX_HISTORY {
            editor.add_to_history(if index % 2 == 0 { "first" } else { "second" });
        }
        assert_eq!(editor.ghost_hint(), None);
        editor.set_text("fir");
        editor.set_prediction(Some("first step".into()));
        editor.clear_history();
        assert_eq!(editor.ghost_hint(), None);
        editor.set_prediction(Some("first step".into()));
        editor.set_text("");
        assert_eq!(editor.ghost_hint(), None);
    }
}
