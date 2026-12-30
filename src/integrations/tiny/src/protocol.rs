use std::io;

use serde::{Deserialize, Serialize};
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncWriteExt};
use tokio::net::unix::OwnedWriteHalf;

pub(crate) const MAX_LINE_BYTES: usize = 256 << 20;

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Line {
  Text(String),
  TooLong,
  End,
}

/// # Errors
pub(crate) async fn read_line<R: AsyncBufRead + Unpin>(
  reader: &mut R,
  limit: usize,
) -> io::Result<Line> {
  let mut buffer = Some(Vec::new());
  loop {
    let available = reader.fill_buf().await?;
    if available.is_empty() {
      if buffer.as_ref().is_some_and(Vec::is_empty) {
        return Ok(Line::End);
      }
      break;
    }
    let (length, ended) = if let Some(at) = available.iter().position(|byte| *byte == b'\n') {
      (at, true)
    } else {
      (available.len(), false)
    };
    if let Some(line) = &mut buffer {
      if line.len() + length > limit {
        buffer = None;
      } else {
        line.extend_from_slice(&available[..length]);
      }
    }
    reader.consume(length + usize::from(ended));
    if ended {
      break;
    }
  }
  let Some(mut line) = buffer else {
    return Ok(Line::TooLong);
  };
  if line.last() == Some(&b'\r') {
    line.pop();
  }
  String::from_utf8(line)
    .map(Line::Text)
    .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))
}

pub(crate) async fn write_line(
  write: &mut OwnedWriteHalf,
  message: &impl Serialize,
) -> io::Result<()> {
  let mut line = Vec::with_capacity(256);
  serde_json::to_writer(&mut line, message).map_err(io::Error::other)?;
  line.push(b'\n');
  write.write_all(&line).await?;
  write.flush().await
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Request {
  Ping,
  Load,
  Chat(ChatRequest),
  Transcribe(TranscribeRequest),
  Speak(SpeakRequest),
  Shutdown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChatRole {
  System,
  User,
  Assistant,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatMessage {
  pub role: ChatRole,
  pub content: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatRequest {
  pub messages: Vec<ChatMessage>,
  pub prefill: String,
  pub stop: Vec<String>,
  pub max_tokens: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StopReason {
  Eos,
  Stop,
  Length,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatReply {
  pub text: String,
  pub stop: StopReason,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Audio {
  pub sample_rate: u32,
  pub samples: Vec<f32>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TranscribeRequest {
  pub audio: Audio,
  pub language: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Transcript {
  pub text: String,
  pub language: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SpeakRequest {
  pub text: String,
  pub voice: String,
  pub speed: f32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum Response {
  Ok { reply: Reply },
  Err { error: WorkerFailure },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Reply {
  Pong { tag: String },
  Loaded,
  Chat(ChatReply),
  Transcript(Transcript),
  Speech(Audio),
  Bye,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, thiserror::Error)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum WorkerFailure {
  #[error("model load failed: {message}")]
  Load { message: String },
  #[error("the model does not serve {op}")]
  Unsupported { op: String },
  #[error("inference failed: {message}")]
  Inference { message: String },
  #[error("bad request: {message}")]
  BadRequest { message: String },
}

#[cfg(test)]
#[path = "protocol_tests.rs"]
mod tests;
