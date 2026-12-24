use crate::wire::{saturate, Writer};
use crate::Entry;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Probe<'a> {
  Nothing,
  Text(&'a str),
  Object(&'a str),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Shown<'a> {
  pub carried: bool,
  pub status: Option<&'a str>,
  pub body: Option<&'a str>,
  pub prefix: Option<&'a str>,
  pub message: &'a str,
}

fn put_text(writer: &mut Writer, text: Option<&str>) {
  writer.optional(text, Writer::prefix);
}

fn put_probe(writer: &mut Writer, probe: Probe<'_>) {
  match probe {
    Probe::Nothing => {
      writer.tag(0);
    }
    Probe::Text(text) => {
      writer.tag(1).prefix(text);
    }
    Probe::Object(text) => {
      writer.tag(2).prefix(text);
    }
  }
}

#[must_use]
pub fn body(body: Probe<'_>, error: Probe<'_>, response: Probe<'_>) -> Option<String> {
  let mut request = Writer::new();
  request.tag(0);
  put_probe(&mut request, body);
  put_probe(&mut request, error);
  put_probe(&mut request, response);
  Entry::ErrorBody.evaluate(&mut request, crate::wire::read_optional_string)
}

#[must_use]
pub fn show(parts: &Shown<'_>) -> String {
  let mut request = Writer::new();
  request.tag(1).bool(parts.carried);
  put_text(&mut request, parts.status);
  put_text(&mut request, parts.body);
  put_text(&mut request, parts.prefix);
  request.prefix(parts.message);
  Entry::ErrorBody.evaluate(&mut request, crate::wire::read_string)
}

#[must_use]
pub fn truncate(text: &str, cap: usize) -> String {
  let mut request = Writer::new();
  request.tag(2).prefix(text).nat(saturate(cap));
  Entry::ErrorBody.evaluate(&mut request, crate::wire::read_string)
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn the_core_shows_the_error() {
    assert_eq!(
      (
        body(
          Probe::Object("{\"x\":1}"),
          Probe::Object(" {\"error\":\"waf\"} "),
          Probe::Nothing,
        ),
        show(&Shown {
          carried: false,
          status: Some("403"),
          body: Some("{\"error\":\"waf\"}"),
          prefix: Some("OpenAI API error"),
          message: "403 status code (no body)",
        }),
        truncate("abcdef", 3),
      ),
      (
        Some("{\"error\":\"waf\"}".to_owned()),
        "OpenAI API error (403): {\"error\":\"waf\"}".to_owned(),
        "abc... [truncated 3 chars]".to_owned(),
      )
    );
  }
}
