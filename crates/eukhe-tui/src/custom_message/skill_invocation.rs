use crate::chat::{ChatEntry, Detail};
use crate::theme::{Theme, ThemeColor};
use crate::{Line, Span};

/// One skill-invocation card (TS `SkillInvocationMessageComponent`): the
/// `[skill]` label and the skill name header, the content markdown under
/// the branch gutter when expanded. Parsed out of a user message whose
/// text is one `<skill ...>` block (TS `parseSkillBlock` in
/// `addMessageToChat`).
#[derive(Debug, Clone, PartialEq)]
pub struct SkillInvocationRow {
  /// The invoked skill's name.
  pub name: String,
  /// The skill content (frontmatter stripped).
  pub content: String,
}

/// The skill-invocation decode for a user message (TS `parseSkillBlock` in
/// `addMessageToChat`'s user case): a message whose text is one
/// `<skill ...>` block renders the expandable card, and a trailing user
/// message after the block renders as its own user block below it
/// (the TS component adds no spacer between them). `None` means the text
/// is an ordinary user prompt.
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

/// The card's header row: the bold `[skill]` label in `customMessageLabel`,
/// a space, and the skill name in `customMessageText` -- the same row in
/// both states (the header never depends on expansion).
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

/// One skill-invocation card (TS `SkillInvocationMessageComponent`, after
/// #2779's one shared layout): the optional leading blank, the `[skill]` +
/// name header, then the content markdown under the branch gutter when
/// expanded (the name lives on the header, never duplicated in the
/// body).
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
