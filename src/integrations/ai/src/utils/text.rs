use std::borrow::Cow;

use eukhe_types::pi_ai::{ContentBlockText, SystemContent, SystemMessage, UserContent};

pub trait MessageContent {
  fn content_text(&self, separator: &str) -> Cow<'_, str>;
}

impl MessageContent for str {
  fn content_text(&self, _separator: &str) -> Cow<'_, str> {
    Cow::Borrowed(self)
  }
}

impl MessageContent for String {
  fn content_text(&self, _separator: &str) -> Cow<'_, str> {
    Cow::Borrowed(self)
  }
}

impl<B: ContentBlockText> MessageContent for [B] {
  fn content_text(&self, separator: &str) -> Cow<'_, str> {
    let mut texts = self.iter().filter_map(ContentBlockText::text_block);
    let Some(first) = texts.next() else {
      return Cow::Borrowed("");
    };
    if let Some(second) = texts.next() {
      Cow::Owned(join_with(
        separator,
        [first, second].into_iter().chain(texts),
      ))
    } else {
      Cow::Borrowed(first)
    }
  }
}

impl<B: ContentBlockText> MessageContent for Vec<B> {
  fn content_text(&self, separator: &str) -> Cow<'_, str> {
    self.as_slice().content_text(separator)
  }
}

impl MessageContent for UserContent {
  fn content_text(&self, separator: &str) -> Cow<'_, str> {
    match self {
      Self::Text(text) => Cow::Borrowed(text),
      Self::Blocks(blocks) => blocks.content_text(separator),
    }
  }
}

impl MessageContent for SystemContent {
  fn content_text(&self, separator: &str) -> Cow<'_, str> {
    match self {
      Self::Text(text) => Cow::Borrowed(text),
      Self::Blocks(blocks) => blocks.content_text(separator),
    }
  }
}

pub(crate) fn join_with<S: AsRef<str>>(
  separator: &str,
  parts: impl IntoIterator<Item = S>,
) -> String {
  let mut out = String::new();
  for (index, part) in parts.into_iter().enumerate() {
    if index > 0 {
      out.push_str(separator);
    }
    out.push_str(part.as_ref());
  }
  out
}

pub const DEFAULT_CONTENT_SEPARATOR: &str = "\n";

#[must_use]
pub fn content_text<'a, C: MessageContent + ?Sized>(
  content: &'a C,
  separator: &str,
) -> Cow<'a, str> {
  content.content_text(separator)
}

#[must_use]
pub fn get_system_message_text(message: &SystemMessage) -> String {
  system_message_text(message).into_owned()
}

pub(super) fn system_message_text(message: &SystemMessage) -> Cow<'_, str> {
  let content = message.content.content_text(DEFAULT_CONTENT_SEPARATOR);
  if message.sections.is_none() {
    return content;
  }
  Cow::Owned(join_prompt_parts(
    std::iter::once(content.as_ref()).chain(section_texts(message, ..)),
  ))
}

#[must_use]
pub fn split_system_message_text(
  message: &SystemMessage,
  breakpoint: &str,
) -> Option<(String, String)> {
  let end = message.sections.as_ref()?.get_index_of(breakpoint)? + 1;
  let content = message.content.content_text(DEFAULT_CONTENT_SEPARATOR);
  Some((
    join_prompt_parts(std::iter::once(content.as_ref()).chain(section_texts(message, ..end))),
    join_prompt_parts(section_texts(message, end..)),
  ))
}

#[must_use]
pub fn split_system_prompt(
  message: Option<&SystemMessage>,
  breakpoint: Option<&str>,
) -> (String, String) {
  let Some(message) = message else {
    return (String::new(), String::new());
  };
  breakpoint
    .and_then(|breakpoint| split_system_message_text(message, breakpoint))
    .unwrap_or_else(|| (get_system_message_text(message), String::new()))
}

fn section_texts(
  message: &SystemMessage,
  range: impl std::ops::RangeBounds<usize>,
) -> impl Iterator<Item = &str> {
  message
    .sections
    .as_ref()
    .and_then(|sections| sections.get_range(range))
    .into_iter()
    .flat_map(|sections| sections.values())
    .filter_map(Option::as_deref)
}

fn join_prompt_parts<'a>(parts: impl IntoIterator<Item = &'a str>) -> String {
  let mut parts = parts.into_iter().filter(|part| !part.is_empty());
  let Some(first) = parts.next() else {
    return String::new();
  };
  let mut text = first.to_owned();
  parts.for_each(|part| {
    text.push_str("\n\n");
    text.push_str(part);
  });
  text
}

#[must_use]
pub fn render_system_message_update(message: &SystemMessage) -> String {
  let mut out = message
    .content
    .content_text(DEFAULT_CONTENT_SEPARATOR)
    .into_owned();
  for (name, value) in message.sections.iter().flatten() {
    if !out.is_empty() {
      out.push_str("\n\n");
    }
    if let Some(value) = value {
      out.push_str("Updated system prompt section \"");
      out.push_str(name);
      out.push_str("\":\n\n");
      out.push_str(value);
    } else {
      out.push_str("Removed system prompt section \"");
      out.push_str(name);
      out.push_str("\".");
    }
  }
  out
}

#[cfg(test)]
#[path = "text_tests.rs"]
mod tests;
