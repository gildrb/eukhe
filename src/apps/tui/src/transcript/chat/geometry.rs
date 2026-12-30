use super::{AssistantMessage, MessageBlock};
use crate::preferences::theme::{Theme, ThemeColor};
use crate::render::markdown::MarkdownStyle;
use crate::render::style::Modifier;

pub(super) fn user_mask(text: &str) -> crate::input::prompt_highlight::PromptTokenMask {
  let (command_end, include_bare_separator) =
    crate::input::prompt_highlight::user_message_command_span(text);
  crate::input::prompt_highlight::PromptTokenMask::new(text, command_end, include_bare_separator)
}

pub(super) fn is_visible(block: &MessageBlock) -> bool {
  let (MessageBlock::Thinking(text) | MessageBlock::Text(text)) = block;
  !text.trim().is_empty()
}

pub(super) fn visible_blocks(message: &AssistantMessage) -> impl Iterator<Item = &MessageBlock> {
  message.blocks.iter().filter(|block| is_visible(block))
}

pub(super) fn is_blank_row(line: &[crate::Span]) -> bool {
  line.iter().all(|span| span.content.trim().is_empty())
}

pub(super) const THINKING_CACHE_TAG: &str = "thinking";

pub(super) const COMMENTARY_CACHE_TAG: &str = "commentary";

pub(super) fn thinking_style(md: &MarkdownStyle, theme: &Theme) -> MarkdownStyle {
  let mut md = md.clone();
  let thinking = theme
    .fg_style(ThemeColor::ThinkingText)
    .add_modifier(Modifier::ITALIC);
  md.syntax = None;
  md.body = thinking;
  md.heading = thinking;
  md.link = thinking;
  md.link_url = thinking;
  md.code = thinking;
  md.code_block = thinking;
  md.code_block_border = thinking;
  md.quote = thinking;
  md.quote_border = thinking;
  md.hr = thinking;
  md.list_bullet = thinking;
  md
}
