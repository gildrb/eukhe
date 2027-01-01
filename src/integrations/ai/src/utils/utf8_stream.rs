use std::ops::Range;

use bytes::Bytes;
use eukhe_chord::context::AbortSignal;

use super::diagnostics::type_error;
use super::response_body::{BodyError, StreamBudget, MAX_EVENT_BYTES};
use crate::utils::diagnostics::Thrown;

#[derive(Debug, Default)]
pub(crate) struct Utf8StreamDecoder {
  pending: Vec<u8>,
}

impl Utf8StreamDecoder {
  pub(crate) fn decode_into(&mut self, bytes: &[u8], out: &mut String) {
    self.pending.extend_from_slice(bytes);
    let mut rest: &[u8] = &self.pending;
    loop {
      match std::str::from_utf8(rest) {
        Ok(text) => {
          out.push_str(text);
          rest = &[];
          break;
        }
        Err(error) => {
          let (valid, after) = rest.split_at(error.valid_up_to());
          out.push_str(std::str::from_utf8(valid).unwrap_or_default());
          let Some(length) = error.error_len() else {
            rest = after;
            break;
          };
          out.push(char::REPLACEMENT_CHARACTER);
          rest = &after[length..];
        }
      }
    }
    let consumed = self.pending.len() - rest.len();
    self.pending.drain(..consumed);
  }

  pub(crate) fn finish_into(&mut self, out: &mut String) {
    if !self.pending.is_empty() {
      self.pending.clear();
      out.push(char::REPLACEMENT_CHARACTER);
    }
  }
}

#[derive(Default)]
pub(crate) struct FrameChunks {
  pending: Bytes,
  budget: StreamBudget,
}

impl FrameChunks {
  pub(crate) fn feed(&mut self, bytes: Bytes) -> Result<(), Thrown> {
    self
      .budget
      .charge(bytes.len())
      .map_err(|error| type_error(error.to_string()))?;
    self.pending = bytes;
    Ok(())
  }

  pub(crate) fn decode(
    &mut self,
    decoder: &mut Utf8StreamDecoder,
    buffer: &mut String,
  ) -> Result<bool, Thrown> {
    let room = MAX_EVENT_BYTES.saturating_sub(buffer.len());
    if room == 0 {
      return Err(type_error(BodyError::TooLarge(MAX_EVENT_BYTES).to_string()));
    }
    if self.pending.is_empty() {
      return Ok(false);
    }
    let bytes = self.pending.split_to(room.min(self.pending.len()));
    decoder.decode_into(&bytes, buffer);
    Ok(true)
  }
}

pub(crate) struct FrameReader<B> {
  decoder: Option<Utf8StreamDecoder>,
  chunks: FrameChunks,
  buffer: String,
  start: usize,
  body: B,
  signal: Option<AbortSignal>,
}

impl<B> FrameReader<B> {
  pub(crate) fn new(body: B, signal: Option<AbortSignal>) -> Self {
    Self {
      decoder: Some(Utf8StreamDecoder::default()),
      chunks: FrameChunks::default(),
      buffer: String::new(),
      start: 0,
      body,
      signal,
    }
  }

  pub(crate) async fn next(
    &mut self,
    split: impl Fn(&str, usize) -> Option<Range<usize>>,
    mut read: impl AsyncFnMut(&mut B, Option<&AbortSignal>) -> Result<Option<Bytes>, Thrown>,
  ) -> Result<Option<&str>, Thrown> {
    let Some(decoder) = &mut self.decoder else {
      return Ok(None);
    };
    let mut searched = 0;
    loop {
      if let Some(delimiter) = split(&self.buffer[self.start..], searched) {
        let frame = &self.buffer[self.start..self.start + delimiter.start];
        self.start += delimiter.end;
        return Ok(Some(frame));
      }
      self.buffer.drain(..self.start);
      self.start = 0;
      searched = self.buffer.len();
      if self.chunks.decode(decoder, &mut self.buffer)? {
        continue;
      }
      let Some(bytes) = read(&mut self.body, self.signal.as_ref()).await? else {
        decoder.finish_into(&mut self.buffer);
        self.decoder = None;
        return Ok((!self.buffer.is_empty()).then_some(self.buffer.as_str()));
      };
      self.chunks.feed(bytes)?;
    }
  }
}
