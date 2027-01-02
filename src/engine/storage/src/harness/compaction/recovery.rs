use eukhe_ai::utils::context_tokens::message_tokens;
use eukhe_tokens::{MessageParts, Part, Tokenizer};
use eukhe_types::pi_ai::{AssistantContentBlock, Message, UserContent, UserContentBlock};

use super::prompt::{SUMMARY_PREFIX, SUMMARY_SUFFIX};
use crate::harness::types::ContextView;

const NOTICE: &str = "Local extract after summarization timed out. Assistant text may be partial; tool activity and other context are omitted. See the original session for the full record.";
const ASSISTANT: &str = "\n\n[Assistant]: ";
const TAIL: &str = "\n\n[Assistant, ending only]: ";

pub(super) struct Extract {
  pub(super) summary: String,
  pub(super) original: u64,
  pub(super) replacement: u64,
  pub(super) preserves: bool,
  pub(super) omissions_marked: bool,
}

enum Passage<'a> {
  Required(&'static str, &'a str),
  Assistant(&'a str),
}

pub(super) fn extract(
  view: &ContextView,
  cut: usize,
  tokenizer: &Tokenizer,
  allowance: u64,
) -> Option<Extract> {
  let mut original = 0_u64;
  let mut passages = Vec::new();
  for (index, contribution) in view.contributions[..cut].iter().enumerate() {
    let label = if index == 0 && view.head.is_some() {
      "\n\n[Previous checkpoint]: "
    } else {
      "\n\n[User]: "
    };
    for message in contribution.iter() {
      match message.as_ref() {
        Message::User(user) => match &user.content {
          UserContent::Text(text) => passages.push(Passage::Required(label, text)),
          UserContent::Blocks(blocks) => {
            for block in blocks {
              let UserContentBlock::Text(text) = block else {
                return None;
              };
              passages.push(Passage::Required(label, &text.text));
            }
          }
        },
        Message::Assistant(assistant) => {
          for block in &assistant.content {
            let AssistantContentBlock::Text(text) = block else {
              continue;
            };
            if !text.text.trim().is_empty() {
              passages.push(Passage::Assistant(&text.text));
            }
          }
        }
        Message::System(_) => continue,
        Message::ToolResult(_) => {}
      }
      original = original.checked_add(message_tokens(tokenizer, message))?;
    }
  }
  let limit = allowance.min(original.saturating_sub(1));
  let mut wrapped = String::new();
  let required = render(&mut wrapped, &passages, None, tokenizer);
  let mut replacement = required;
  let budget = limit.saturating_sub(required);
  let mut selected = recent(&passages, tokenizer, budget);
  if let Some(start) = selected {
    replacement = render(&mut wrapped, &passages, Some(start), tokenizer);
    if replacement > limit {
      let excess = replacement - limit;
      selected = recent(&passages, tokenizer, budget.saturating_sub(excess));
      replacement = render(&mut wrapped, &passages, selected, tokenizer);
    }
    if replacement > limit {
      selected = None;
      replacement = render(&mut wrapped, &passages, None, tokenizer);
    }
  }
  if selected.is_none() && !passages.iter().any(Passage::has_required_text) {
    return None;
  }
  wrapped.truncate(wrapped.len() - SUMMARY_SUFFIX.len());
  wrapped.drain(..SUMMARY_PREFIX.len());
  let summary = wrapped;
  let mut cursor = 0;
  let mut preserves = true;
  for passage in &passages {
    if let Passage::Required(_, text) = passage {
      if text.is_empty() {
        continue;
      }
      let Some(found) = summary[cursor..].find(text) else {
        preserves = false;
        break;
      };
      cursor += found + text.len();
    }
  }
  let omissions_marked = summary.contains(NOTICE);
  Some(Extract {
    summary,
    original,
    replacement,
    preserves,
    omissions_marked,
  })
}

impl Passage<'_> {
  fn has_required_text(&self) -> bool {
    matches!(self, Self::Required(_, text) if !text.trim().is_empty())
  }
}

fn render(
  wrapped: &mut String,
  passages: &[Passage<'_>],
  start: Option<(usize, usize)>,
  tokenizer: &Tokenizer,
) -> u64 {
  wrapped.clear();
  wrapped.push_str(SUMMARY_PREFIX);
  wrapped.push_str(NOTICE);
  for (index, passage) in passages.iter().enumerate() {
    let (label, text) = match *passage {
      Passage::Required(label, text) => (label, text),
      Passage::Assistant(text) => {
        let Some((first, offset)) = start else {
          continue;
        };
        if index < first {
          continue;
        }
        if index == first && offset > 0 {
          (TAIL, &text[offset..])
        } else {
          (ASSISTANT, text)
        }
      }
    };
    wrapped.push_str(label);
    wrapped.push_str(text);
  }
  wrapped.push_str(SUMMARY_SUFFIX);
  tokenizer.count_message(&MessageParts::Plain(vec![Part::Text(wrapped)]))
}

fn recent(
  passages: &[Passage<'_>],
  tokenizer: &Tokenizer,
  mut remaining: u64,
) -> Option<(usize, usize)> {
  let mut start = None;
  for (index, passage) in passages.iter().enumerate().rev() {
    let Passage::Assistant(text) = *passage else {
      continue;
    };
    let cost = tokenizer.count_fragments(&[ASSISTANT, text]);
    if cost <= remaining {
      remaining -= cost;
      start = Some((index, 0));
    } else {
      if let Some(budget) = remaining.checked_sub(tokenizer.count_text(TAIL)) {
        let offset = suffix_start(text, tokenizer, budget);
        if !text[offset..].trim().is_empty() {
          start = Some((index, offset));
        }
      }
      break;
    }
  }
  start
}

fn suffix_start(text: &str, tokenizer: &Tokenizer, mut remaining: u64) -> usize {
  let mut low = 0;
  let mut high = text.len();
  while low < high && remaining > 0 {
    let middle = text.floor_char_boundary(low.midpoint(high));
    let cost = tokenizer.count_text(&text[middle..high]);
    if cost <= remaining {
      remaining -= cost;
      high = middle;
    } else if middle == low {
      break;
    } else {
      low = middle;
    }
  }
  high
}

#[cfg(test)]
mod tests {
  use std::sync::Arc;

  use eukhe_ai::providers::faux::{
    faux_assistant_message, faux_text, faux_thinking, FauxAssistantMessageOptions,
  };
  use eukhe_types::pi_ai::{ImageContent, TextContent, UserMessage};

  use super::*;

  fn view(messages: Vec<Message>) -> ContextView {
    let messages: Vec<_> = messages.into_iter().map(Arc::new).collect();
    ContextView {
      head: None,
      entries: Vec::new(),
      contributions: messages
        .iter()
        .map(|message| Arc::from([Arc::clone(message)]))
        .collect(),
      messages,
    }
  }

  fn user(content: UserContent) -> Message {
    Message::User(UserMessage {
      content,
      timestamp: 0,
    })
  }

  #[test]
  fn keeps_verbatim_text_and_recent_answer_without_reasoning_or_retained_tail() {
    let tokenizer = Tokenizer::unknown_model();
    let prior = format!("{SUMMARY_PREFIX}previous state\n{SUMMARY_SUFFIX}");
    let context = view(vec![
      user(UserContent::Blocks(vec![UserContentBlock::Text(
        TextContent::new(prior.clone()),
      )])),
      Message::Assistant(faux_assistant_message(
        vec![
          faux_text(" older".repeat(500)),
          faux_thinking("not public"),
          faux_text("latest answer"),
        ],
        FauxAssistantMessageOptions::default(),
      )),
      user(UserContent::Text("  keep\nthis  ".to_owned())),
      user(UserContent::Text("retained tail".to_owned())),
    ]);
    let Some(result) = extract(&context, 3, &tokenizer, 180) else {
      panic!("user text and latest answer fit");
    };
    let Some((before, after)) = result.summary.split_once("latest answer") else {
      panic!("lost the most recent answer");
    };
    assert!(before.contains(&prior));
    assert!(after.contains("  keep\nthis  "));
    assert!(!result.summary.contains("not public"));
    assert!(!result.summary.contains("retained tail"));
    assert_eq!(
      result.original,
      context.messages[..3]
        .iter()
        .map(|message| message_tokens(&tokenizer, message))
        .sum::<u64>()
    );
    let wrapped = format!("{SUMMARY_PREFIX}{}{SUMMARY_SUFFIX}", result.summary);
    assert_eq!(
      result.replacement,
      message_tokens(&tokenizer, &user(UserContent::Text(wrapped)))
    );
    assert!(result.replacement <= 180 && result.replacement < result.original);
  }

  #[test]
  fn reports_full_mandatory_cost_instead_of_truncating_to_fit() {
    let tokenizer = Tokenizer::unknown_model();
    let text = " résumé".repeat(100);
    let context = view(vec![user(UserContent::Text(text.clone()))]);
    let Some(result) = extract(&context, 1, &tokenizer, 1) else {
      panic!("text is representable even when the policy must reject its cost");
    };
    assert!(result.summary.contains(&text));
    assert!(result.replacement > result.original && result.replacement > 1);
  }

  #[test]
  fn assistant_excerpt_ends_on_the_original_multibyte_text() {
    let tokenizer = Tokenizer::unknown_model();
    let text = format!("{}最終結果", "文章".repeat(500));
    let context = view(vec![Message::Assistant(faux_assistant_message(
      vec![faux_text(text)],
      FauxAssistantMessageOptions::default(),
    ))]);
    let Some(result) = extract(&context, 1, &tokenizer, 150) else {
      panic!("room for a partial answer");
    };
    assert!(result.summary.ends_with("最終結果"));
    assert!(result.replacement <= 150 && result.replacement < result.original);
  }

  #[test]
  fn refuses_missing_user_media_and_reasoning_only_prefixes() {
    let tokenizer = Tokenizer::unknown_model();
    let media = view(vec![user(UserContent::Blocks(vec![
      UserContentBlock::Text(TextContent::new("inspect this")),
      UserContentBlock::Image(ImageContent::default()),
    ]))]);
    let private = view(vec![Message::Assistant(faux_assistant_message(
      vec![faux_thinking("hidden".repeat(500))],
      FauxAssistantMessageOptions::default(),
    ))]);
    assert!(extract(&media, 1, &tokenizer, 500).is_none());
    assert!(extract(&private, 1, &tokenizer, 500).is_none());
  }
}
