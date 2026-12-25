use super::*;
use crate::theme::ColorMode;

fn theme() -> Theme {
  Theme::builtin("forge", ColorMode::TrueColor)
}

fn flat(row: &Line) -> String {
  row.iter().map(|s| s.content.as_str()).collect()
}

#[test]
fn entries_decode_the_card_and_args() {
  // TS `parseSkillBlock`: the block card plus the trailing argument
  // text as its own user block.
  let entries = skill_invocation_entries(
            "<skill name=\"lookup\" location=\"/s/SKILL.md\">\nRun one query.\n</skill>\n\nfind parity tuis",
        )
        .expect("parses");
  assert_eq!(
    entries,
    vec![
      ChatEntry::SkillInvocation(Box::new(SkillInvocationRow {
        name: "lookup".to_string(),
        content: "Run one query.".to_string(),
      })),
      ChatEntry::User {
        text: "find parity tuis".to_string()
      },
    ]
  );
  // A block without arguments renders the card alone.
  let entries = skill_invocation_entries(
    "<skill name=\"lookup\" location=\"/s/SKILL.md\">\nRun one query.\n</skill>",
  )
  .expect("parses");
  assert!(matches!(
    entries.as_slice(),
    [ChatEntry::SkillInvocation(_)]
  ));
  // Every other user text is an ordinary prompt.
  assert!(skill_invocation_entries("hello world").is_none());
  assert!(skill_invocation_entries("/skill:lookup find tuis").is_none());
}

/// The collapsed card is the header row alone: no box, no pad rows,
/// no bold-name body.
#[test]
fn collapsed_header_row() {
  let row = SkillInvocationRow {
    name: "lookup".to_string(),
    content: "Run one query.".to_string(),
  };
  let rows = render_skill_invocation(&row, Detail::Overview, &theme(), 40, true);
  let trimmed: Vec<String> = rows
    .iter()
    .map(|row| flat(row).trim_end().to_string())
    .collect();
  assert_eq!(trimmed, vec!["", " [skill] lookup"], "{rows:?}");
  // The label is the shared `customMessageLabel` span, the name the
  // `customMessageText` fg.
  assert_eq!(
    rows[1][1],
    super::super::render::custom_message_label("skill", &theme())
  );
  assert_eq!(
    rows[1][3].style.fg,
    theme().fg_style(ThemeColor::CustomMessageText).fg
  );
  // The skill content stays out of the collapsed card.
  assert!(!trimmed.iter().any(|row| row.contains("Run one query.")));
  // Without the leading blank the header row leads.
  let rows = render_skill_invocation(&row, Detail::Overview, &theme(), 40, false);
  assert_eq!(rows.len(), 1, "{rows:?}");
}
