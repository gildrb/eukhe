/// A parsed skill block from a user message.
#[derive(Debug, Clone, PartialEq)]
pub struct ParsedSkillBlock {
  /// The invoked skill's name (`<skill name="...">`).
  pub name: String,
  /// The skill file path (`<skill location="...">`).
  pub location: String,
  /// The block body (the skill content, frontmatter stripped).
  pub content: String,
  /// The user text that followed the block (`None` when the submission
  /// carried no arguments).
  pub user_message: Option<String>,
}

/// The block opener both sides emit byte-identically (TS
/// `AgentSession._expandSkillCommand`).
const BLOCK_OPEN: &str = "<skill name=\"";

/// Parse a skill block from message text.
///
/// Mirrors the TS `parseSkillBlock` anchored match: the text must BE one
/// block (`^<skill name="..." location="...">\n[body]\n</skill>`), with an
/// optional `\n\n`-separated user message after it. Like the TS regex's
/// non-greedy body group, the body closes at the FIRST `\n</skill>` whose
/// tail can still satisfy the match (empty, or `\n\n` plus trailing text);
/// a body containing earlier close tags keeps them. Returns `None` when
/// the text is not a skill block.
#[must_use]
pub fn parse_skill_block(text: &str) -> Option<ParsedSkillBlock> {
  let rest = text.strip_prefix(BLOCK_OPEN)?;
  let (name, rest) = rest.split_once('"')?;
  let rest = rest.strip_prefix(" location=\"")?;
  let (location, rest) = rest.split_once('"')?;
  let body = rest.strip_prefix(">\n")?;
  let close = "\n</skill>";
  let mut search_from = 0usize;
  loop {
    let end = body[search_from..].find(close)? + search_from;
    let tail = &body[end + close.len()..];
    let user_message = match tail.strip_prefix("\n\n") {
      Some(trailing) if !trailing.is_empty() => {
        let trimmed = trailing.trim();
        (!trimmed.is_empty()).then(|| trimmed.to_string())
      }
      _ if tail.is_empty() => None,
      // This close tag cannot satisfy the anchored match; the TS
      // regex extends its non-greedy body past it.
      _ => {
        search_from = end + 1;
        continue;
      }
    };
    return Some(ParsedSkillBlock {
      name: name.to_string(),
      location: location.to_string(),
      content: body[..end].to_string(),
      user_message,
    });
  }
}

#[cfg(test)]
#[path = "skill_blocks_tests.rs"]
mod tests;
