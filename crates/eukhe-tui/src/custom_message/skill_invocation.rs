use crate::chat::{ChatEntry, Detail};
use crate::theme::{Theme, ThemeColor};
use crate::{Line, Span};

#[derive(Debug, Clone, PartialEq)]
pub struct SkillInvocationRow {
  pub name: String,
  pub content: String,
}

#[must_use]
pub fn skill_invocation_entries(text: &str) -> Option<Vec<ChatEntry>> {
  let block = eukhe_types::skill_blocks::parse_skill_block(text)?;
  let mut entries = vec![ChatEntry::SkillInvocation(Box::new(SkillInvocationRow {
    name: block.name,
    content: block.content,
  }))];
  if let Some(user_message) = block.user_message {
    entries.push(ChatEntry::User { text: user_message });
  }
  Some(entries)
}

fn skill_header(row: &SkillInvocationRow, theme: &Theme) -> Line {
  vec![
    super::render::custom_message_label("skill", theme),
    Span::raw(" ".to_string()),
    Span::styled(
      row.name.clone(),
      theme.fg_style(ThemeColor::CustomMessageText),
    ),
  ]
}

#[must_use]
pub fn render_skill_invocation(
  row: &SkillInvocationRow,
  detail: Detail,
  theme: &Theme,
  width: usize,
  leading: bool,
) -> Vec<Line> {
  super::render::markdown_card(
    &skill_header(row, theme),
    Some(&row.content),
    detail,
    theme,
    width,
    leading,
  )
}

#[cfg(test)]
mod tests {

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
    let entries = skill_invocation_entries(
      "<skill name=\"lookup\" location=\"/s/SKILL.md\">\nRun one query.\n</skill>",
    )
    .expect("parses");
    assert!(matches!(
      entries.as_slice(),
      [ChatEntry::SkillInvocation(_)]
    ));
    assert!(skill_invocation_entries("hello world").is_none());
    assert!(skill_invocation_entries("/skill:lookup find tuis").is_none());
  }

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
    assert_eq!(
      rows[1][1],
      super::super::render::custom_message_label("skill", &theme())
    );
    assert_eq!(
      rows[1][3].style.fg,
      theme().fg_style(ThemeColor::CustomMessageText).fg
    );
    assert!(!trimmed.iter().any(|row| row.contains("Run one query.")));
    let rows = render_skill_invocation(&row, Detail::Overview, &theme(), 40, false);
    assert_eq!(rows.len(), 1, "{rows:?}");
  }
}
