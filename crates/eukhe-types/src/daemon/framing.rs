use anyhow::{anyhow, Context, Result};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

pub const FRAME_PREFIX_BYTES: usize = 8;
const READ_CHUNK_BYTES: usize = 8192;
const MOVED_PAYLOAD_BYTES: usize = 64 * 1024;

#[derive(Debug, Clone, Copy)]
pub struct PrivateFrameLimits {
  pub max_header_bytes: usize,
  pub max_payload_bytes: usize,
}

pub const DEFAULT_PRIVATE_FRAME_LIMITS: PrivateFrameLimits = PrivateFrameLimits {
  max_header_bytes: 1024 * 1024,
  max_payload_bytes: 1024 * 1024 * 1024,
};

impl Default for PrivateFrameLimits {
  fn default() -> Self {
    DEFAULT_PRIVATE_FRAME_LIMITS
  }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrivateFrame {
  pub header: serde_json::Value,
  pub payload: Vec<u8>,
}

fn assert_frame_length(name: &str, value: usize, maximum: usize) -> Result<()> {
  if value > maximum {
    return Err(anyhow!("Invalid private frame {name}: {value}"));
  }
  Ok(())
}

/// # Errors
fn encode_frame_header(
  header: &serde_json::Value,
  payload_len: usize,
  limits: PrivateFrameLimits,
  /*reserve_after_header*/ reserve_after_header: usize,
) -> Result<Vec<u8>> {
  let header_bytes = serde_json::to_vec(header).context("serialize private frame header")?;
  assert_frame_length("header length", header_bytes.len(), limits.max_header_bytes)?;
  assert_frame_length("payload length", payload_len, limits.max_payload_bytes)?;
  let mut frame =
    Vec::with_capacity(FRAME_PREFIX_BYTES + header_bytes.len() + reserve_after_header);
  // Wire widths: the prefix packs lengths as u32 BE, which the decoder
  // reads back; limits were asserted just above.
  #[allow(clippy::cast_possible_truncation)]
  let header_len = header_bytes.len() as u32;
  #[allow(clippy::cast_possible_truncation)]
  let payload_len = payload_len as u32;
  frame.extend_from_slice(&header_len.to_be_bytes());
  frame.extend_from_slice(&payload_len.to_be_bytes());
  frame.extend_from_slice(&header_bytes);
  Ok(frame)
}

/// # Errors
pub fn encode_private_frame(
  header: &serde_json::Value,
  payload: &[u8],
  limits: PrivateFrameLimits,
) -> Result<Vec<u8>> {
  let mut frame = encode_frame_header(header, payload.len(), limits, payload.len())?;
  frame.extend_from_slice(payload);
  Ok(frame)
}

#[derive(Debug, Default)]
pub struct PrivateFrameDecoder {
  buffer: Vec<u8>,
  limits: PrivateFrameLimits,
}

const KEPT_BUFFER_BYTES: usize = 64 * 1024;

impl PrivateFrameDecoder {
  #[must_use]
  pub fn new(limits: PrivateFrameLimits) -> Self {
    Self {
      buffer: Vec::new(),
      limits,
    }
  }

  #[must_use]
  pub fn buffered_bytes(&self) -> usize {
    self.buffer.len()
  }

  /// # Errors
  pub fn push(&mut self, chunk: &[u8]) -> Result<Vec<PrivateFrame>> {
    self.buffer.extend_from_slice(chunk);
    let mut frames = Vec::new();
    let mut offset = 0usize;
    while self.buffer.len() - offset >= FRAME_PREFIX_BYTES {
      let prefix = &self.buffer[offset..offset + FRAME_PREFIX_BYTES];
      let header_len = u32::from_be_bytes([prefix[0], prefix[1], prefix[2], prefix[3]]) as usize;
      let payload_len = u32::from_be_bytes([prefix[4], prefix[5], prefix[6], prefix[7]]) as usize;
      assert_frame_length("header length", header_len, self.limits.max_header_bytes)?;
      assert_frame_length("payload length", payload_len, self.limits.max_payload_bytes)?;
      if header_len == 0 {
        return Err(anyhow!("Private frame header cannot be empty"));
      }
      let frame_len = FRAME_PREFIX_BYTES + header_len + payload_len;
      if self.buffer.len() - offset < frame_len {
        self.buffer.drain(..offset);
        self
          .buffer
          .reserve_exact(frame_len + READ_CHUNK_BYTES - self.buffer.len());
        return Ok(frames);
      }
      let header_start = offset + FRAME_PREFIX_BYTES;
      let payload_start = header_start + header_len;
      let header: serde_json::Value =
        serde_json::from_slice(&self.buffer[header_start..payload_start])
          .map_err(|e| anyhow!("Invalid private frame header JSON: {e}"))?;
      if !header.is_object() {
        return Err(anyhow!("Invalid private frame routing header"));
      }
      let payload = if payload_len < MOVED_PAYLOAD_BYTES {
        let payload = self.buffer[payload_start..payload_start + payload_len].to_vec();
        offset += frame_len;
        payload
      } else {
        let rest = self.buffer.split_off(offset + frame_len);
        let mut payload = std::mem::replace(&mut self.buffer, rest);
        payload.drain(..payload_start);
        offset = 0;
        payload
      };
      frames.push(PrivateFrame { header, payload });
    }
    if offset > 0 {
      self.buffer.drain(..offset);
      self
        .buffer
        .shrink_to(KEPT_BUFFER_BYTES.max(self.buffer.len()));
    }
    Ok(frames)
  }

  /// # Errors
  pub fn finish(&self) -> Result<()> {
    if !self.buffer.is_empty() {
      return Err(anyhow!(
        "Private frame channel ended with {} incomplete bytes",
        self.buffer.len()
      ));
    }
    Ok(())
  }
}

/// # Errors
pub async fn write_frame<W: AsyncWrite + Unpin>(
  writer: &mut W,
  header: &serde_json::Value,
  payload: &[u8],
  limits: PrivateFrameLimits,
) -> Result<()> {
  let frame = encode_private_frame(header, payload, limits)?;
  writer.write_all(&frame).await?;
  writer.flush().await?;
  Ok(())
}

/// # Errors
pub async fn write_frame_segments<W: AsyncWrite + Unpin>(
  writer: &mut W,
  header: &serde_json::Value,
  payload: &[u8],
  limits: PrivateFrameLimits,
) -> Result<()> {
  let prefix = encode_frame_header(header, payload.len(), limits, 0)?;
  writer.write_all(&prefix).await?;
  writer.write_all(payload).await?;
  writer.flush().await?;
  Ok(())
}

pub struct PrivateFrameReader<R> {
  reader: R,
  decoder: PrivateFrameDecoder,
  queue: std::collections::VecDeque<PrivateFrame>,
}

impl<R: AsyncRead + Unpin> PrivateFrameReader<R> {
  pub fn new(reader: R, limits: PrivateFrameLimits) -> Self {
    Self {
      reader,
      decoder: PrivateFrameDecoder::new(limits),
      queue: std::collections::VecDeque::new(),
    }
  }

  pub fn buffered_bytes(&self) -> usize {
    self.decoder.buffered_bytes()
  }

  /// # Errors
  pub async fn read_frame(&mut self) -> Result<Option<PrivateFrame>> {
    let mut chunk = [0u8; READ_CHUNK_BYTES];
    loop {
      if let Some(frame) = self.queue.pop_front() {
        return Ok(Some(frame));
      }
      let read = self.reader.read(&mut chunk).await?;
      if read == 0 {
        self
          .decoder
          .finish()
          .with_context(|| "private frame channel ended mid-frame")?;
        return Ok(None);
      }
      let frames = self.decoder.push(&chunk[..read])?;
      self.queue.extend(frames);
    }
  }
}

#[cfg(test)]
#[path = "framing_tests.rs"]
mod tests;
