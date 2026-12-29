use anyhow::{Context, Result};
use eukhe_types::daemon::framing::{
  encode_frame_header, encode_private_frame, PrivateFrame, PrivateFrameDecoder, PrivateFrameLimits,
  READ_CHUNK_BYTES,
};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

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
  let prefix = encode_frame_header(header, payload.len(), limits)?;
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
