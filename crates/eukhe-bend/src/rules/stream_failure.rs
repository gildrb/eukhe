use eukhe_types::pi_ai::StreamFailureKind;

use crate::wire::{read_optional_string, read_string, Reader, WireError, Writer, NAT_MAX};
use crate::Entry;

/// The content block a dropped stream was inside.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Block {
  Thinking,
  Text,
  ToolCall,
  /// No block had opened yet.
  None,
}

/// What a message names besides its cause.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Qualified<'a> {
  pub kind: StreamFailureKind,
  pub provider_error_type: Option<&'a str>,
  pub status: Option<u16>,
  pub detail: Option<&'a str>,
  pub request_id: Option<&'a str>,
}

/// The facts of an HTTP error the cause comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HttpFacts<'a> {
  pub message: &'a str,
  pub status: Option<u16>,
  /// The body's `error.type` (or `code`).
  pub body_type: Option<&'a str>,
  /// The body's `error.message`.
  pub body_message: Option<&'a str>,
  /// The error's own wire code.
  pub code: Option<&'a str>,
  /// The SDK's error class name.
  pub sdk_name: Option<&'a str>,
  pub request_id: Option<&'a str>,
}

/// The cause of an HTTP error.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HttpCause {
  pub kind: StreamFailureKind,
  pub provider_error_type: Option<String>,
  /// The user's message; `None` when the cause is unknown and the raw
  /// message stays.
  pub message: Option<String>,
}

/// Both Bend entries use the declaration order of `StreamFailureKind`.
pub(super) const fn kind_tag(kind: StreamFailureKind) -> u32 {
  kind as u32
}

fn read_kind(reader: &mut Reader<'_>) -> Result<StreamFailureKind, WireError> {
  let tag = reader.tag_of(14, "a stream failure kind")?;
  Ok(StreamFailureKind::ALL[tag as usize])
}

fn put_text(writer: &mut Writer, text: Option<&str>) {
  writer.optional(text, Writer::prefix);
}

pub(super) fn put_status(writer: &mut Writer, status: Option<u16>) {
  writer.optional(status.map(u64::from), Writer::nat);
}

/// The cause of a failure of the provider error type (when there is none,
/// the text the caller gives instead) and the HTTP status.
#[must_use]
pub fn classify(provider_error_type: Option<&str>, status: Option<u16>) -> StreamFailureKind {
  let mut request = Writer::new();
  request.tag(0);
  put_text(&mut request, provider_error_type);
  put_status(&mut request, status);
  Entry::StreamFailure.evaluate(&mut request, read_kind)
}

/// The user's message: `Provider overloaded (overloaded_error, 529):
/// <detail> [request_id: <id>]`.
#[must_use]
pub fn message(parts: &Qualified<'_>) -> String {
  let mut request = Writer::new();
  request.tag(1).tag(kind_tag(parts.kind));
  put_text(&mut request, parts.provider_error_type);
  put_status(&mut request, parts.status);
  put_text(&mut request, parts.detail);
  put_text(&mut request, parts.request_id);
  Entry::StreamFailure.evaluate(&mut request, read_string)
}

/// The cause, provider error type and message of an HTTP error.
#[must_use]
pub fn http(facts: &HttpFacts<'_>) -> HttpCause {
  let mut request = Writer::new();
  request.tag(2).prefix(facts.message);
  put_status(&mut request, facts.status);
  put_text(&mut request, facts.body_type);
  put_text(&mut request, facts.body_message);
  put_text(&mut request, facts.code);
  put_text(&mut request, facts.sdk_name);
  put_text(&mut request, facts.request_id);
  Entry::StreamFailure.evaluate(&mut request, |reader| {
    Ok(HttpCause {
      kind: read_kind(reader)?,
      provider_error_type: read_optional_string(reader)?,
      message: read_optional_string(reader)?,
    })
  })
}

/// The cause and message of a stream that ended with the provider stop
/// reason `raw` (None: none) that maps to an error.
#[must_use]
pub fn from_stop(raw: Option<&str>, request_id: Option<&str>) -> (StreamFailureKind, String) {
  let mut request = Writer::new();
  request.tag(3);
  put_text(&mut request, raw);
  put_text(&mut request, request_id);
  Entry::StreamFailure.evaluate(&mut request, |reader| {
    Ok((read_kind(reader)?, reader.str()?.to_owned()))
  })
}

/// The message of a stream the provider ended inside `block` without its
/// terminal marker.
#[must_use]
pub fn dropped(block: Block) -> String {
  let tag = block as u32;
  let mut request = Writer::new();
  request.tag(4).tag(tag);
  Entry::StreamFailure.evaluate(&mut request, read_string)
}

/// The message of a stream with no event for `idle_ms` (the deadline as
/// the host writes it).
#[must_use]
pub fn stalled(idle_ms: &str) -> String {
  let mut request = Writer::new();
  request.tag(5).prefix(idle_ms);
  Entry::StreamFailure.evaluate(&mut request, read_string)
}

/// A repeated line as a message shows it: its first 80 chars and `…` when
/// it is longer.
#[must_use]
pub fn shown(line: &str) -> String {
  let mut request = Writer::new();
  request.tag(6).prefix(line);
  Entry::StreamFailure.evaluate(&mut request, read_string)
}

/// The message of a stream whose last `limit` lines repeat with a period
/// of `period` lines, `quoted` the shown line quoted, and the period it
/// records (at least 1).
#[must_use]
pub fn repeating(limit: u32, period: u32, quoted: &str) -> (String, u32) {
  let mut request = Writer::new();
  request
    .tag(7)
    .nat(u64::from(limit))
    .nat(u64::from(period))
    .prefix(quoted);
  Entry::StreamFailure.evaluate(&mut request, |reader| {
    Ok((reader.str()?.to_owned(), reader.u32()?))
  })
}

/// `NAT_MAX` bounds every number this entry sends: statuses and counts are
/// `u16` and `u32`.
const _: () = assert!(u32::MAX as u64 <= NAT_MAX);

#[cfg(test)]
#[path = "stream_failure_tests.rs"]
mod tests;
