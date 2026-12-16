//! Streaming UTF-8 decoding (TS `TextDecoder` with `{ stream: true }`):
//! invalid sequences become U+FFFD, an incomplete trailing sequence waits
//! for the next chunk.

use std::ops::Range;

use bytes::Bytes;
use eukhe_chord::context::AbortSignal;

use crate::utils::diagnostics::Thrown;

#[derive(Debug, Default)]
pub(crate) struct Utf8StreamDecoder {
    pending: Vec<u8>,
}

impl Utf8StreamDecoder {
    /// Decode `bytes` onto `out`, keeping an incomplete trailing sequence.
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

    /// [`Self::decode_into`] a new string.
    pub(crate) fn decode(&mut self, bytes: &[u8]) -> String {
        let mut out = String::new();
        self.decode_into(bytes, &mut out);
        out
    }

    /// `decoder.decode()` at end of input: a pending incomplete sequence
    /// becomes one U+FFFD.
    pub(crate) fn finish_into(&mut self, out: &mut String) {
        if !self.pending.is_empty() {
            self.pending.clear();
            out.push(char::REPLACEMENT_CHARACTER);
        }
    }
}

/// UTF-8 event frames. Buffered frames precede the next transport read;
/// only the provider knows how to cancel that read and classify failures.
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

    /// `split` sees the entire pending frame and how many bytes it has
    /// searched before this chunk. Only unbounded grammars can skip a prefix.
    /// A frame borrows the decoded buffer until the next pull.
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
            // Compact once per chunk, not once per frame.
            self.buffer.drain(..self.start);
            self.start = 0;
            searched = self.buffer.len();
            let Some(bytes) = read(&mut self.body, self.signal.as_ref()).await? else {
                // Flushing can append U+FFFD, never a delimiter.
                decoder.finish_into(&mut self.buffer);
                self.decoder = None;
                return Ok((!self.buffer.is_empty()).then_some(self.buffer.as_str()));
            };
            decoder.decode_into(&bytes, &mut self.buffer);
        }
    }
}
