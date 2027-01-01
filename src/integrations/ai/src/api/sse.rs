use bytes::{Buf, Bytes};

use crate::utils::response_body::{BodyError, StreamBudget, MAX_EVENT_BYTES};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Dialect {
  Anthropic,
  OpenAi,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct ServerSentEvent {
  pub(super) event: Option<String>,
  pub(super) data: String,
  pub(super) raw: String,
}

impl ServerSentEvent {
  fn record(&mut self, bytes: &[u8], dialect: Dialect) {
    let line = String::from_utf8_lossy(bytes);
    let (field, value) = line.split_once(':').unwrap_or((&line, ""));
    let value = value.strip_prefix(' ').unwrap_or(value);
    if field == "event" {
      self.event = Some(value.to_owned());
    } else if field == "data" {
      // The final newline distinguishes an empty field from no data.
      self.data.reserve(value.len() + 1);
      self.data.push_str(value);
      self.data.push('\n');
    }
    if dialect == Dialect::Anthropic {
      if !self.raw.is_empty() {
        self.raw.push_str("\\n");
      }
      self.raw.push_str(&line);
    }
  }

  fn take(&mut self) -> Option<Self> {
    if self.event.as_deref().is_none_or(str::is_empty) && self.data.is_empty() {
      *self = Self::default();
      return None;
    }
    self.data.pop();
    Some(std::mem::take(self))
  }
}

pub(super) struct Decoder {
  dialect: Dialect,
  chunk: Bytes,
  line: Vec<u8>,
  skip_lf: bool,
  event_bytes: usize,
  budget: StreamBudget,
  event: ServerSentEvent,
}

impl Decoder {
  pub(super) fn new(dialect: Dialect) -> Self {
    Self {
      dialect,
      chunk: Bytes::new(),
      line: Vec::new(),
      skip_lf: false,
      event_bytes: 0,
      budget: StreamBudget::default(),
      event: ServerSentEvent::default(),
    }
  }

  pub(super) fn append(&mut self, chunk: Bytes) -> Result<(), BodyError> {
    self.budget.charge(chunk.len())?;
    self.chunk = chunk;
    Ok(())
  }

  pub(super) fn next(&mut self) -> Result<Option<ServerSentEvent>, BodyError> {
    while !self.chunk.is_empty() {
      if std::mem::take(&mut self.skip_lf) && self.chunk.first() == Some(&b'\n') {
        self.chunk.advance(1);
        continue;
      }
      let end = self
        .chunk
        .iter()
        .position(|byte| matches!(byte, b'\r' | b'\n'))
        .unwrap_or(self.chunk.len());
      let delimiter = self.chunk.get(end).copied();
      let count = end + usize::from(delimiter.is_some());
      if count > MAX_EVENT_BYTES - self.event_bytes {
        return Err(BodyError::TooLarge(MAX_EVENT_BYTES));
      }
      self.event_bytes += count;
      self.line.extend_from_slice(&self.chunk[..end]);
      self.chunk.advance(count);
      let Some(delimiter) = delimiter else { break };
      self.skip_lf = delimiter == b'\r';
      if self.line.is_empty() {
        self.event_bytes = 0;
        if let Some(event) = self.event.take() {
          return Ok(Some(event));
        }
      } else {
        self.event.record(&self.line, self.dialect);
        self.line.clear();
      }
    }
    Ok(None)
  }

  pub(super) fn finish(mut self) -> Option<ServerSentEvent> {
    if !self.line.is_empty() {
      self.event.record(&self.line, self.dialect);
    }
    self.event.take()
  }
}
