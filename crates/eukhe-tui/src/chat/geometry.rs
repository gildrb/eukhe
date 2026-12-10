//! Shared chat framing decisions.
use super::{AssistantMessage, MessageBlock};
use crate::markdown::MarkdownStyle;
use crate::theme::{Theme, ThemeColor};

pub(super) fn user_mask(text: &str) -> crate::prompt_highlight::PromptTokenMask {
    let (command_end, include_bare_separator) =
        crate::prompt_highlight::user_message_command_span(text);
    crate::prompt_highlight::PromptTokenMask::new(text, command_end, include_bare_separator)
}

pub(super) fn visible_blocks(message: &AssistantMessage) -> Vec<&MessageBlock> {
    message
        .blocks
        .iter()
        .filter(|block| match block {
            MessageBlock::Thinking(text) | MessageBlock::Text(text) => !text.trim().is_empty(),
        })
        .collect()
}

/// The cache tag step commentary renders under.
pub(super) const COMMENTARY_CACHE_TAG: &str = "commentary";

/// Step commentary's style: the body text in the secondary tier
/// (`muted`), every other markdown element as the answer has it.
pub(super) fn commentary_style(md: &MarkdownStyle, theme: &Theme) -> MarkdownStyle {
    let mut md = md.clone();
    md.body = theme.fg_style(ThemeColor::Muted);
    md
}
