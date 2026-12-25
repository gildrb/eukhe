use crate::wire::{read_bool, read_optional_string, read_string, Reader, Writer};
use crate::Entry;

#[must_use]
pub fn gemini_major(id: &str) -> Option<String> {
  let mut request = Writer::new();
  request.tag(0).prefix(id);
  Entry::AiText.evaluate(&mut request, read_optional_string)
}

#[must_use]
pub fn api_version(text: &str) -> bool {
  let mut request = Writer::new();
  request.tag(1).prefix(text);
  Entry::AiText.evaluate(&mut request, read_bool)
}

#[must_use]
pub fn data_url(text: &str) -> Option<(&str, &str)> {
  let mut request = Writer::new();
  request.tag(2).chunks(text);
  let mime_chars = Entry::AiText.evaluate(&mut request, |reader| reader.optional(Reader::nat))?;
  let body = text.strip_prefix("data:")?;
  let mime_end = char_offset(body, mime_chars)?;
  let data = body[mime_end..].strip_prefix(";base64,")?;
  Some((&body[..mime_end], data))
}

#[must_use]
pub fn event_boundary(buffer: &str) -> Option<std::ops::Range<usize>> {
  let mut request = Writer::new();
  request.tag(3).prefix(buffer);
  let (start, len) = Entry::AiText.evaluate(&mut request, |reader| {
    reader.optional(|span| Ok((span.nat()?, span.nat()?)))
  })?;
  let begin = char_offset(buffer, start)?;
  let end = begin + char_offset(&buffer[begin..], len)?;
  Some(begin..end)
}

#[must_use]
pub fn lines(raw: &str) -> Vec<String> {
  let mut request = Writer::new();
  request.tag(4).prefix(raw);
  Entry::AiText.evaluate(&mut request, |reader| reader.list(read_string))
}

fn char_offset(text: &str, n: u64) -> Option<usize> {
  let n = usize::try_from(n).ok()?;
  text
    .char_indices()
    .map(|(at, _)| at)
    .chain(std::iter::once(text.len()))
    .nth(n)
}

#[cfg(test)]
#[path = "ai_text_tests.rs"]
mod tests;
