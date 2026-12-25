#[derive(Debug, Clone, PartialEq)]
pub struct ParsedSkillBlock {
  pub name: String,
  pub location: String,
  pub content: String,
  pub user_message: Option<String>,
}

const BLOCK_OPEN: &str = "<skill name=\"";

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
