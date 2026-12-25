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
#[path = "skill_invocation_tests.rs"]
mod tests;
