use super::*;

/// The clipped text is [`CAP`] characters in all, marker included: so
/// a clipped tool result is never split again.
#[test]
fn cap_keeps_head_and_tail_within_the_cap() {
  let text = format!("{}{}{}", "a".repeat(CAP), "b".repeat(10), "c".repeat(CAP));
  let capped = cap_text(&text);
  assert_eq!(
    (capped.chars().count(), capped, cap_text("short")),
    (
      CAP,
      format!(
        "{}\n[... 30042 characters cut ...]\n{}",
        "a".repeat(14_984),
        "c".repeat(14_984)
      ),
      "short".to_string()
    )
  );
}

#[test]
fn cap_counts_characters_not_bytes() {
  let within = "é".repeat(CAP);
  let over = "é".repeat(CAP + 2);
  assert_eq!(
    (cap_text(&within), cap_text(&over)),
    (
      within,
      format!(
        "{}\n[... 31 characters cut ...]\n{}",
        "é".repeat(14_985),
        "é".repeat(14_986)
      )
    )
  );
}

/// A long text is split, never cut: at a line break in a piece's second
/// half, else at the cap; the pieces join back to the text.
#[test]
fn long_texts_split_into_messages_without_losing_anything() {
  let first = format!("{}\n", "a".repeat(CAP - 10));
  let second = "é".repeat(CAP + 5);
  let text = format!("{first}{second}");
  assert_eq!(
    (split_text(&text), split_text("short")),
    (
      vec![first, "é".repeat(CAP), "é".repeat(5)],
      vec!["short".to_string()]
    )
  );
}

/// Logs written before the agent-reply kind took the agent's name say
/// `talk`: they keep loading, as `eukhe`, and new lines say `eukhe`.
#[test]
fn old_talk_lines_read_as_eukhe() {
  let old: Kind = serde_json::from_str("\"talk\"").unwrap();
  assert_eq!(
    (old, serde_json::to_string(&old).unwrap()),
    (Kind::Eukhe, "\"eukhe\"".to_string())
  );
}
