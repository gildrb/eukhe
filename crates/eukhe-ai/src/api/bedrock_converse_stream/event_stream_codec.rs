//! The AWS `vnd.amazon.eventstream` binary framing of Bedrock responses:
//! `getChunkedStream` (message reassembly from body chunks) and
//! `EventStreamCodec.decode` (`splitMessage` with its CRC-32 checks plus
//! `HeaderMarshaller.parse`) of `@smithy/core/event-streams`, with the same
//! error texts.

// Decode failures are the thrown JS `Error`s (`ErrorObject`); cold path.
#![allow(clippy::result_large_err)]

use eukhe_types::pi_ai::IndexMap;

use crate::utils::diagnostics::ErrorObject;

const PRELUDE_MEMBER_LENGTH: usize = 4;
const PRELUDE_LENGTH: usize = PRELUDE_MEMBER_LENGTH * 2;
const CHECKSUM_LENGTH: usize = 4;
const MINIMUM_MESSAGE_LENGTH: usize = PRELUDE_LENGTH + CHECKSUM_LENGTH * 2;

/// V8's `DataView` bounds error.
const OUT_OF_BOUNDS: &str = "Offset is outside the bounds of the DataView";

/// One event-stream header value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum HeaderValue {
    Bool(bool),
    Byte(i8),
    Short(i16),
    Integer(i32),
    Long(i64),
    Binary(Vec<u8>),
    String(String),
    /// Milliseconds since the epoch.
    Timestamp(i64),
    Uuid(String),
}

impl HeaderValue {
    /// JS `String(header.value)` (timestamps as their epoch milliseconds).
    pub(crate) fn to_js_string(&self) -> String {
        match self {
            Self::Bool(value) => value.to_string(),
            Self::Byte(value) => value.to_string(),
            Self::Short(value) => value.to_string(),
            Self::Integer(value) => value.to_string(),
            Self::Long(value) | Self::Timestamp(value) => value.to_string(),
            Self::Binary(bytes) => bytes
                .iter()
                .map(u8::to_string)
                .collect::<Vec<_>>()
                .join(","),
            Self::String(value) | Self::Uuid(value) => value.clone(),
        }
    }
}

/// A decoded message: headers (a later duplicate replaces an earlier one, as
/// in the SDK's header object) and the body bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct EventMessage {
    pub(crate) headers: IndexMap<String, HeaderValue>,
    pub(crate) body: Vec<u8>,
}

fn range_error() -> ErrorObject {
    ErrorObject::named("RangeError", OUT_OF_BOUNDS)
}

/// `getChunkedStream`: reassembles whole messages from response body chunks
/// by their length prelude.
#[derive(Default)]
pub(crate) struct MessageChunker {
    prefix: [u8; PRELUDE_MEMBER_LENGTH],
    prefix_len: usize,
    message: Vec<u8>,
    total_length: usize,
}

impl MessageChunker {
    /// Feed one body chunk: the messages it completes, in order; a framing
    /// failure ends the list (and the stream).
    pub(crate) fn push(&mut self, chunk: &[u8]) -> Vec<Result<Vec<u8>, ErrorObject>> {
        let mut out = Vec::new();
        let mut offset = 0;
        while offset < chunk.len() {
            if self.message.is_empty() {
                let wanted = PRELUDE_MEMBER_LENGTH - self.prefix_len;
                let take = wanted.min(chunk.len() - offset);
                self.prefix[self.prefix_len..self.prefix_len + take]
                    .copy_from_slice(&chunk[offset..offset + take]);
                self.prefix_len += take;
                offset += take;
                if self.prefix_len < PRELUDE_MEMBER_LENGTH {
                    break;
                }
                self.prefix_len = 0;
                let size = u32::from_be_bytes(self.prefix) as usize;
                if size < PRELUDE_MEMBER_LENGTH {
                    // `new DataView(new Uint8Array(size).buffer).setUint32(0, …)`.
                    out.push(Err(range_error()));
                    return out;
                }
                self.message = Vec::with_capacity(size);
                self.message.extend_from_slice(&self.prefix);
                self.total_length = size;
            }
            let take = (self.total_length - self.message.len()).min(chunk.len() - offset);
            self.message
                .extend_from_slice(&chunk[offset..offset + take]);
            offset += take;
            if self.message.len() == self.total_length {
                out.push(Ok(std::mem::take(&mut self.message)));
            }
        }
        out
    }

    /// The end of the body: an incomplete message is a truncation.
    pub(crate) fn finish(&self) -> Result<(), ErrorObject> {
        // The SDK ignores a partial prefix. Once the length is known a
        // complete message has already been emitted by `push`.
        if !self.message.is_empty() {
            return Err(ErrorObject::new("Truncated event message received."));
        }
        Ok(())
    }
}

fn read_u32(bytes: &[u8], at: usize) -> u32 {
    u32::from_be_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
}

/// `EventStreamCodec.decode`.
pub(crate) fn decode_message(message: &[u8]) -> Result<EventMessage, ErrorObject> {
    let byte_length = message.len();
    if byte_length < MINIMUM_MESSAGE_LENGTH {
        return Err(ErrorObject::new(
            "Provided message too short to accommodate event stream message overhead",
        ));
    }
    let message_length = read_u32(message, 0) as usize;
    if byte_length != message_length {
        return Err(ErrorObject::new(
            "Reported message length does not match received message length",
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
        body: body.to_vec(),
    })
}

/// A bounds-checked reader over the header section.
struct HeaderReader<'a>(&'a [u8]);

impl HeaderReader<'_> {
    fn read<const N: usize>(&mut self) -> Result<[u8; N], ErrorObject> {
        let (bytes, rest) = self.0.split_first_chunk().ok_or_else(range_error)?;
        self.0 = rest;
        Ok(*bytes)
    }

    fn take(&mut self, length: usize) -> Result<&[u8], ErrorObject> {
        let (bytes, rest) = self.0.split_at_checked(length).ok_or_else(range_error)?;
        self.0 = rest;
        Ok(bytes)
    }

    fn length_prefixed(&mut self) -> Result<&[u8], ErrorObject> {
        let length = usize::from(u16::from_be_bytes(self.read()?));
        self.take(length)
    }
}

/// `HeaderMarshaller.parse`.
fn parse_headers(bytes: &[u8]) -> Result<IndexMap<String, HeaderValue>, ErrorObject> {
    let mut out = IndexMap::new();
    let mut reader = HeaderReader(bytes);
    while !reader.0.is_empty() {
        let [name_length] = reader.read()?;
        let name = String::from_utf8_lossy(reader.take(usize::from(name_length))?).into_owned();
        let [tag] = reader.read()?;
        let value = match tag {
            0 => HeaderValue::Bool(true),
            1 => HeaderValue::Bool(false),
            2 => HeaderValue::Byte(i8::from_be_bytes(reader.read()?)),
            3 => HeaderValue::Short(i16::from_be_bytes(reader.read()?)),
            4 => HeaderValue::Integer(i32::from_be_bytes(reader.read()?)),
            5 => HeaderValue::Long(i64::from_be_bytes(reader.read()?)),
            6 => HeaderValue::Binary(reader.length_prefixed()?.to_vec()),
            7 => {
                HeaderValue::String(String::from_utf8_lossy(reader.length_prefixed()?).into_owned())
            }
            8 => HeaderValue::Timestamp(i64::from_be_bytes(reader.read()?)),
            9 => {
                let uuid = hex::encode(reader.take(16)?);
                HeaderValue::Uuid(format!(
                    "{}-{}-{}-{}-{}",
                    &uuid[..8],
                    &uuid[8..12],
                    &uuid[12..16],
                    &uuid[16..20],
                    &uuid[20..]
                ))
            }
            _ => return Err(ErrorObject::new("Unrecognized header type tag")),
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
        let mut bytes = first.clone();
        bytes.extend_from_slice(&second);
        let mut chunker = MessageChunker::default();
        let mut messages = Vec::new();
        for chunk in bytes.chunks(3) {
            messages.extend(chunker.push(chunk));
        }
        assert_eq!(messages, vec![Ok(first.clone()), Ok(second)]);
        assert_eq!(chunker.finish(), Ok(()));
        let decoded = decode_message(&first).expect("decodes");
        assert_eq!(
            decoded.headers.get(":event-type"),
            Some(&HeaderValue::String("messageStart".into()))
        );
        assert_eq!(decoded.body, br#"{"role":"assistant"}"#);
    }

    #[test]
    fn reports_truncation_at_the_end_of_the_body() {
        let message = event("{}");
        let mut chunker = MessageChunker::default();
        assert_eq!(chunker.push(&message[..message.len() - 3]).len(), 0);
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
        assert_eq!(
            decode_message(&message),
            Err(ErrorObject::new(format!(
                "The message checksum ({actual}) did not match the expected value of {expected}"
            )))
        );
    }
}
