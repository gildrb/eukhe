//! The AWS `vnd.amazon.eventstream` binary framing of Bedrock responses:
//! `getChunkedStream` (message reassembly from body chunks) and
//! `EventStreamCodec.decode` (`splitMessage` with its CRC-32 checks plus
//! `HeaderMarshaller.parse`) of `@smithy/core/event-streams`, with the same
//! error texts.

// Decode failures are the thrown JS `Error`s (`ErrorObject`); cold path.
#![allow(clippy::result_large_err)]

use std::borrow::Cow;

use eukhe_types::pi_ai::IndexMap;
use uuid::Uuid;

use crate::utils::diagnostics::ErrorObject;
use crate::utils::text::join_with;

const PRELUDE_MEMBER_LENGTH: usize = 4;
const PRELUDE_LENGTH: usize = PRELUDE_MEMBER_LENGTH * 2;
const CHECKSUM_LENGTH: usize = 4;
const MINIMUM_MESSAGE_LENGTH: usize = PRELUDE_LENGTH + CHECKSUM_LENGTH * 2;

/// V8's `DataView` bounds error.
const OUT_OF_BOUNDS: &str = "Offset is outside the bounds of the DataView";

/// One event-stream header value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum HeaderValue<'a> {
    Bool(bool),
    Integer(i64),
    Binary(&'a [u8]),
    String(Cow<'a, str>),
    Uuid(Uuid),
}

impl HeaderValue<'_> {
    /// JS `String(header.value)` (timestamps as their epoch milliseconds).
    pub(crate) fn to_js_string(&self) -> String {
        match self {
            Self::Bool(value) => value.to_string(),
            Self::Integer(value) => value.to_string(),
            Self::Binary(bytes) => join_with(",", bytes.iter().map(u8::to_string)),
            Self::String(value) => value.to_string(),
            Self::Uuid(value) => value.to_string(),
        }
    }
}

/// A decoded message: headers (a later duplicate replaces an earlier one, as
/// in the SDK's header object) and the body bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct EventMessage<'a> {
    pub(crate) headers: IndexMap<Cow<'a, str>, HeaderValue<'a>>,
    pub(crate) body: &'a [u8],
}

fn range_error() -> ErrorObject {
    ErrorObject::named("RangeError", OUT_OF_BOUNDS)
}

/// `getChunkedStream`: reassembles whole messages from response body chunks
/// by their length prelude.
#[derive(Default)]
pub(crate) struct MessageChunker {
    buffer: Vec<u8>,
    consumed: usize,
}

impl MessageChunker {
    /// Compact only when another chunk is needed, never between frames.
    pub(crate) fn append(&mut self, chunk: &[u8]) {
        self.buffer.drain(..self.consumed);
        self.consumed = 0;
        self.buffer.extend_from_slice(chunk);
    }

    /// The length prelude bounds the frame before any checksum or header read.
    pub(crate) fn next_message(&mut self) -> Result<Option<EventMessage<'_>>, ErrorObject> {
        let remaining = &self.buffer[self.consumed..];
        if remaining.len() < PRELUDE_MEMBER_LENGTH {
            return Ok(None);
        }
        let size = read_u32(remaining, 0) as usize;
        if size < PRELUDE_MEMBER_LENGTH {
            return Err(range_error());
        }
        let Some(frame) = remaining.get(..size) else {
            return Ok(None);
        };
        self.consumed += size;
        decode_message(frame).map(Some)
    }

    /// After draining all complete messages, the SDK ignores a partial
    /// length prefix but rejects a truncated frame with a known length.
    pub(crate) fn finish(&self) -> Result<(), ErrorObject> {
        if self.buffer.len() - self.consumed >= PRELUDE_MEMBER_LENGTH {
            return Err(ErrorObject::new("Truncated event message received."));
        }
        Ok(())
    }
}

fn read_u32(bytes: &[u8], at: usize) -> u32 {
    u32::from_be_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
}

/// `EventStreamCodec.decode` of exactly one length-delimited frame.
fn decode_message(message: &[u8]) -> Result<EventMessage<'_>, ErrorObject> {
    let byte_length = message.len();
    if byte_length < MINIMUM_MESSAGE_LENGTH {
        return Err(ErrorObject::new(
            "Provided message too short to accommodate event stream message overhead",
        ));
    }
    let header_length = read_u32(message, PRELUDE_MEMBER_LENGTH) as usize;
    let expected_prelude_checksum = read_u32(message, PRELUDE_LENGTH);
    let expected_message_checksum = read_u32(message, byte_length - CHECKSUM_LENGTH);
    let mut hasher = crc32fast::Hasher::new();
    hasher.update(&message[..PRELUDE_LENGTH]);
    let prelude_checksum = hasher.clone().finalize();
    if expected_prelude_checksum != prelude_checksum {
        return Err(ErrorObject::new(format!(
            "The prelude checksum specified in the message ({expected_prelude_checksum}) does not match the calculated CRC32 checksum ({prelude_checksum})"
        )));
    }
    hasher.update(&message[PRELUDE_LENGTH..byte_length - CHECKSUM_LENGTH]);
    let message_checksum = hasher.finalize();
    if expected_message_checksum != message_checksum {
        return Err(ErrorObject::new(format!(
            "The message checksum ({message_checksum}) did not match the expected value of {expected_message_checksum}"
        )));
    }
    let payload = &message[PRELUDE_LENGTH + CHECKSUM_LENGTH..byte_length - CHECKSUM_LENGTH];
    let (headers, body) = payload
        .split_at_checked(header_length)
        .ok_or_else(|| ErrorObject::named("RangeError", "Invalid typed array length"))?;
    Ok(EventMessage {
        headers: parse_headers(headers)?,
        body,
    })
}

/// A bounds-checked reader over the header section.
struct HeaderReader<'a>(&'a [u8]);

impl<'a> HeaderReader<'a> {
    fn read<const N: usize>(&mut self) -> Result<[u8; N], ErrorObject> {
        let (bytes, rest) = self.0.split_first_chunk().ok_or_else(range_error)?;
        self.0 = rest;
        Ok(*bytes)
    }

    fn take(&mut self, length: usize) -> Result<&'a [u8], ErrorObject> {
        let (bytes, rest) = self.0.split_at_checked(length).ok_or_else(range_error)?;
        self.0 = rest;
        Ok(bytes)
    }

    fn length_prefixed(&mut self) -> Result<&'a [u8], ErrorObject> {
        let length = usize::from(u16::from_be_bytes(self.read()?));
        self.take(length)
    }
}

/// `HeaderMarshaller.parse`.
fn parse_headers(bytes: &[u8]) -> Result<IndexMap<Cow<'_, str>, HeaderValue<'_>>, ErrorObject> {
    let mut out = IndexMap::new();
    let mut reader = HeaderReader(bytes);
    while !reader.0.is_empty() {
        let [name_length] = reader.read()?;
        let name = String::from_utf8_lossy(reader.take(usize::from(name_length))?);
        let [tag] = reader.read()?;
        let value = match tag {
            0 => HeaderValue::Bool(true),
            1 => HeaderValue::Bool(false),
            2 => HeaderValue::Integer(i64::from(i8::from_be_bytes(reader.read()?))),
            3 => HeaderValue::Integer(i64::from(i16::from_be_bytes(reader.read()?))),
            4 => HeaderValue::Integer(i64::from(i32::from_be_bytes(reader.read()?))),
            // Timestamps (epoch milliseconds) and longs both render as signed integers.
            5 | 8 => HeaderValue::Integer(i64::from_be_bytes(reader.read()?)),
            6 => HeaderValue::Binary(reader.length_prefixed()?),
            7 => HeaderValue::String(String::from_utf8_lossy(reader.length_prefixed()?)),
            9 => HeaderValue::Uuid(Uuid::from_bytes(reader.read()?)),
            10..=u8::MAX => return Err(ErrorObject::new("Unrecognized header type tag")),
        };
        out.insert(name, value);
    }
    Ok(out)
}

/// `EventStreamCodec.encode` for string headers: frames one message (used by
/// tests and mock servers).
#[cfg(test)]
pub(crate) fn encode_message(headers: &[(&str, &str)], body: &[u8]) -> Vec<u8> {
    let mut header_bytes = Vec::new();
    for (name, value) in headers {
        header_bytes.push(u8::try_from(name.len()).unwrap_or(u8::MAX));
        header_bytes.extend_from_slice(name.as_bytes());
        header_bytes.push(7);
        header_bytes
            .extend_from_slice(&u16::try_from(value.len()).unwrap_or(u16::MAX).to_be_bytes());
        header_bytes.extend_from_slice(value.as_bytes());
    }
    let length = header_bytes.len() + body.len() + 16;
    let mut out = Vec::with_capacity(length);
    out.extend_from_slice(&u32::try_from(length).unwrap_or(u32::MAX).to_be_bytes());
    out.extend_from_slice(
        &u32::try_from(header_bytes.len())
            .unwrap_or(u32::MAX)
            .to_be_bytes(),
    );
    let prelude_crc = crc32fast::hash(&out);
    out.extend_from_slice(&prelude_crc.to_be_bytes());
    out.extend_from_slice(&header_bytes);
    out.extend_from_slice(body);
    let message_crc = crc32fast::hash(&out);
    out.extend_from_slice(&message_crc.to_be_bytes());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(body: &str) -> Vec<u8> {
        encode_message(
            &[(":message-type", "event"), (":event-type", "messageStart")],
            body.as_bytes(),
        )
    }

    #[test]
    fn reassembles_messages_split_across_chunks() {
        let first = event(r#"{"role":"assistant"}"#);
        let second = event("{}");
        let mut bytes = first;
        bytes.extend_from_slice(&second);
        let mut chunker = MessageChunker::default();
        let mut messages = Vec::new();
        for chunk in bytes.chunks(3) {
            chunker.append(chunk);
            while let Some(message) = chunker.next_message().expect("valid frame") {
                messages.push((
                    message.headers[":event-type"].to_js_string(),
                    message.body.to_vec(),
                ));
            }
        }
        assert_eq!(
            messages,
            vec![
                (
                    "messageStart".to_owned(),
                    br#"{"role":"assistant"}"#.to_vec()
                ),
                ("messageStart".to_owned(), b"{}".to_vec()),
            ]
        );
        assert_eq!(chunker.finish(), Ok(()));
    }

    #[test]
    fn reports_truncation_at_the_end_of_the_body() {
        let message = event("{}");
        let mut chunker = MessageChunker::default();
        chunker.append(&message[..message.len() - 3]);
        assert_eq!(chunker.next_message(), Ok(None));
        assert_eq!(
            chunker.finish(),
            Err(ErrorObject::new("Truncated event message received."))
        );
    }

    #[test]
    fn verifies_the_message_checksum_like_the_sdk() {
        let mut message = event(r#"{"role":"assistant"}"#);
        let last = message.len() - 1;
        message[last] ^= 0xff;
        let expected = read_u32(&message, message.len() - 4);
        let actual = crc32fast::hash(&message[..message.len() - 4]);
        let mut chunker = MessageChunker::default();
        chunker.append(&message);
        assert_eq!(
            chunker.next_message(),
            Err(ErrorObject::new(format!(
                "The message checksum ({actual}) did not match the expected value of {expected}"
            )))
        );
    }
}
