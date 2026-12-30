use std::ops::Range;

use bytes::Bytes;
use eukhe_chord::context::AbortSignal;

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

  pub(crate) fn decode(&mut self, bytes: &[u8]) -> String {
    let mut out = String::new();
    self.decode_into(bytes, &mut out);
    out
  }

  pub(crate) fn finish_into(&mut self, out: &mut String) {
    if !self.pending.is_empty() {
      self.pending.clear();
      out.push(char::REPLACEMENT_CHARACTER);
    }
  }
}

pub(crate) struct FrameReader<B> {
  decoder: Option<Utf8StreamDecoder>,
  buffer: String,
  start: usize,
  body: B,
  signal: Option<AbortSignal>,
}

impl<B> FrameReader<B> {
  pub(crate) fn new(body: B, signal: Option<AbortSignal>) -> Self {
    Self {
      decoder: Some(Utf8StreamDecoder::default()),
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
      let Some(bytes) = read(&mut self.body, self.signal.as_ref()).await? else {
        decoder.finish_into(&mut self.buffer);
        self.decoder = None;
        return Ok((!self.buffer.is_empty()).then_some(self.buffer.as_str()));
      };
      decoder.decode_into(&bytes, &mut self.buffer);
    }
  }
}
