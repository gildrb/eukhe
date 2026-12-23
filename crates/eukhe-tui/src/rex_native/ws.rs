//! A minimal RFC 6455 WebSocket client over a Unix stream: the handshake
//! and framing the Rex control API needs. No extensions and no compression.
//!
//! The control thread polls with a short read timeout, so `read` returns
//! `None` on timeout and leaves a partial frame in the buffer for the next
//! call.

use std::io::{self, Read, Write};
use std::os::unix::net::UnixStream;
use std::time::Duration;

use base64::Engine as _;

const GUID: &str = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11";
const MAX_MESSAGE: usize = 1 << 20;

pub enum Message {
  Text(String),
  Close,
}

pub struct WebSocket {
  stream: UnixStream,
  buf: Vec<u8>,
  pos: usize,
  joined: Option<Vec<u8>>,
}

impl WebSocket {
  /// Upgrade `stream` to a Rex control WebSocket.
  pub fn connect(mut stream: UnixStream) -> io::Result<Self> {
    let key = random_key();
    let request = format!(
      "GET /api/control HTTP/1.1\r\n\
       Host: localhost\r\n\
       Upgrade: websocket\r\n\
       Connection: Upgrade\r\n\
       Sec-WebSocket-Key: {key}\r\n\
       Sec-WebSocket-Version: 13\r\n\
       Sec-WebSocket-Protocol: rex.control.v1\r\n\r\n"
    );
    stream.write_all(request.as_bytes())?;
    stream.flush()?;
    stream.set_read_timeout(Some(Duration::from_millis(20)))?;

    let mut head = Vec::new();
    let mut byte = [0u8; 1];
    while !head.ends_with(b"\r\n\r\n") {
      if head.len() > 8192 {
        return Err(io::Error::new(
          io::ErrorKind::InvalidData,
          "Rex handshake response too large",
        ));
      }
      stream.read_exact(&mut byte)?;
      head.push(byte[0]);
    }
    let head = String::from_utf8_lossy(&head);
    check_response(&head, &key)?;
    Ok(Self {
      stream,
      buf: Vec::new(),
      pos: 0,
      joined: None,
    })
  }

  /// The next complete message, or `None` while the read timed out.
  pub fn read(&mut self) -> io::Result<Option<Message>> {
    loop {
      if let Some(message) = self.parse()? {
        return Ok(Some(message));
      }
      let mut chunk = [0u8; 4096];
      match self.stream.read(&mut chunk) {
        Ok(0) => return Ok(Some(Message::Close)),
        Ok(n) => self.buf.extend_from_slice(&chunk[..n]),
        Err(error)
          if matches!(
            error.kind(),
            io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
          ) =>
        {
          return Ok(None);
        }
        Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
        Err(error) => return Err(error),
      }
    }
  }

  /// Send one masked text frame.
  pub fn send_text(&mut self, text: &str) -> io::Result<()> {
    self.write_frame(0x1, text.as_bytes())
  }

  /// Send one masked close frame.
  pub fn send_close(&mut self) -> io::Result<()> {
    let mut body = [0u8; 2];
    body.copy_from_slice(&1000u16.to_be_bytes());
    self.write_frame(0x8, &body)
  }

  fn write_frame(&mut self, opcode: u8, payload: &[u8]) -> io::Result<()> {
    let mask = random_mask();
    let mut header = Vec::with_capacity(14);
    header.push(0x80 | opcode);
    let len = payload.len();
    if len < 126 {
      header.push(0x80 | len as u8);
    } else if u16::try_from(len).is_ok() {
      header.push(0x80 | 0x7eu8);
      header.extend_from_slice(&(len as u16).to_be_bytes());
    } else {
      header.push(0x80 | 0x7fu8);
      header.extend_from_slice(&(len as u64).to_be_bytes());
    }
    header.extend_from_slice(&mask);
    let masked: Vec<u8> = payload
      .iter()
      .enumerate()
      .map(|(i, byte)| byte ^ mask[i % 4])
      .collect();
    self.stream.write_all(&header)?;
    self.stream.write_all(&masked)?;
    self.stream.flush()
  }

  fn parse(&mut self) -> io::Result<Option<Message>> {
    let rest = &self.buf[self.pos..];
    if rest.len() < 2 {
      return Ok(None);
    }
    let fin = rest[0] & 0x80 != 0;
    if rest[0] & 0x70 != 0 {
      return Err(io::Error::new(
        io::ErrorKind::InvalidData,
        "Rex sent reserved WebSocket bits",
      ));
    }
    let opcode = rest[0] & 0x0f;
    if rest[1] & 0x80 != 0 {
      return Err(io::Error::new(
        io::ErrorKind::InvalidData,
        "Rex sent a masked WebSocket frame",
      ));
    }
    let len7 = rest[1] & 0x7f;
    let header_len = match len7 {
      126 => 4,
      127 => 10,
      _ => 2,
    };
    if rest.len() < header_len {
      return Ok(None);
    }
    let payload_len = match len7 {
      126 => u16::from_be_bytes([rest[2], rest[3]]) as usize,
      127 => {
        let mut bytes = [0u8; 8];
        bytes.copy_from_slice(&rest[2..10]);
        u64::from_be_bytes(bytes) as usize
      }
      _ => len7 as usize,
    };
    let control = opcode >= 0x8;
    if control && (!fin || payload_len > 125) {
      return Err(io::Error::new(
        io::ErrorKind::InvalidData,
        "Rex sent a malformed control frame",
      ));
    }
    if payload_len > MAX_MESSAGE {
      return Err(io::Error::new(
        io::ErrorKind::InvalidData,
        "Rex message too large",
      ));
    }
    if rest.len() - header_len < payload_len {
      return Ok(None);
    }
    let start = self.pos + header_len;
    let end = start + payload_len;
    let payload = self.buf[start..end].to_vec();
    self.pos = end;
    if self.pos == self.buf.len() {
      self.buf.clear();
      self.pos = 0;
    }
    match opcode {
      0x1 => {
        if self.joined.is_some() {
          return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Rex sent an unfinished message",
          ));
        }
        if fin {
          return finish_text(payload).map(Some);
        }
        self.joined = Some(payload);
        Ok(None)
      }
      0x0 => {
        let Some(joined) = self.joined.as_mut() else {
          return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Rex sent an unexpected continuation",
          ));
        };
        joined.extend_from_slice(&payload);
        if fin {
          let text = self.joined.take().unwrap_or_default();
          finish_text(text).map(Some)
        } else {
          Ok(None)
        }
      }
      0x9 => {
        self.write_frame(0xa, &payload)?;
        Ok(None)
      }
      0xa => Ok(None),
      0x8 => Ok(Some(Message::Close)),
      _ => Err(io::Error::new(
        io::ErrorKind::InvalidData,
        format!("Rex sent an unknown WebSocket opcode {opcode}"),
      )),
    }
  }
}

fn finish_text(payload: Vec<u8>) -> io::Result<Message> {
  String::from_utf8(payload)
    .map(Message::Text)
    .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))
}

fn check_response(head: &str, key: &str) -> io::Result<()> {
  let mut lines = head.split("\r\n");
  let status = lines.next().unwrap_or_default();
  if !status.starts_with("HTTP/1.1 101") {
    return Err(io::Error::new(
      io::ErrorKind::InvalidData,
      format!("Rex refused the WebSocket upgrade: {status}"),
    ));
  }
  let expected = accept_for(key);
  let mut upgrade = false;
  let mut accepted = false;
  let mut protocol = false;
  for line in lines {
    let Some((name, value)) = line.split_once(':') else {
      continue;
    };
    let value = value.trim();
    if name.eq_ignore_ascii_case("upgrade") {
      upgrade = value.eq_ignore_ascii_case("websocket");
    } else if name.eq_ignore_ascii_case("sec-websocket-accept") {
      accepted = value == expected;
    } else if name.eq_ignore_ascii_case("sec-websocket-protocol") {
      protocol = value == "rex.control.v1";
    } else if name.eq_ignore_ascii_case("sec-websocket-extensions") {
      return Err(io::Error::new(
        io::ErrorKind::InvalidData,
        "Rex sent an unexpected WebSocket extension",
      ));
    }
  }
  if !upgrade || !accepted || !protocol {
    return Err(io::Error::new(
      io::ErrorKind::InvalidData,
      "Rex sent an invalid WebSocket upgrade response",
    ));
  }
  Ok(())
}

fn accept_for(key: &str) -> String {
  let mut bytes = Vec::with_capacity(key.len() + GUID.len());
  bytes.extend_from_slice(key.as_bytes());
  bytes.extend_from_slice(GUID.as_bytes());
  base64::engine::general_purpose::STANDARD.encode(sha1(&bytes))
}

fn random_key() -> String {
  let mut nonce = [0u8; 16];
  if let Ok(mut file) = std::fs::File::open("/dev/urandom") {
    let _ = file.read_exact(&mut nonce);
  }
  base64::engine::general_purpose::STANDARD.encode(nonce)
}

fn random_mask() -> [u8; 4] {
  let mut mask = [0u8; 4];
  if let Ok(mut file) = std::fs::File::open("/dev/urandom") {
    let _ = file.read_exact(&mut mask);
  }
  mask
}

/// SHA-1 (FIPS 180-4), for the WebSocket accept value.
fn sha1(input: &[u8]) -> [u8; 20] {
  let mut hash: [u32; 5] = [
    0x6745_2301,
    0xefcd_ab89,
    0x98ba_dcfe,
    0x1032_5476,
    0xc3d2_e1f0,
  ];
  let bit_len = (input.len() as u64) * 8;
  let mut data = input.to_vec();
  data.push(0x80);
  while data.len() % 64 != 56 {
    data.push(0);
  }
  data.extend_from_slice(&bit_len.to_be_bytes());
  let (blocks, _) = data.as_chunks::<64>();
  for block in blocks {
    let mut schedule = [0u32; 80];
    for (i, word) in schedule.iter_mut().take(16).enumerate() {
      *word = u32::from_be_bytes([
        block[i * 4],
        block[i * 4 + 1],
        block[i * 4 + 2],
        block[i * 4 + 3],
      ]);
    }
    for i in 16..80 {
      schedule[i] =
        (schedule[i - 3] ^ schedule[i - 8] ^ schedule[i - 14] ^ schedule[i - 16]).rotate_left(1);
    }
    let (mut h0, mut h1, mut h2, mut h3, mut h4) = (hash[0], hash[1], hash[2], hash[3], hash[4]);
    for (i, word) in schedule.iter().enumerate() {
      let (function, constant) = match i {
        0..=19 => ((h1 & h2) | ((!h1) & h3), 0x5a82_7999),
        20..=39 => (h1 ^ h2 ^ h3, 0x6ed9_eba1),
        40..=59 => ((h1 & h2) | (h1 & h3) | (h2 & h3), 0x8f1b_bcdc),
        _ => (h1 ^ h2 ^ h3, 0xca62_c1d6),
      };
      let temp = h0
        .rotate_left(5)
        .wrapping_add(function)
        .wrapping_add(h4)
        .wrapping_add(constant)
        .wrapping_add(*word);
      h4 = h3;
      h3 = h2;
      h2 = h1.rotate_left(30);
      h1 = h0;
      h0 = temp;
    }
    hash[0] = hash[0].wrapping_add(h0);
    hash[1] = hash[1].wrapping_add(h1);
    hash[2] = hash[2].wrapping_add(h2);
    hash[3] = hash[3].wrapping_add(h3);
    hash[4] = hash[4].wrapping_add(h4);
  }
  let mut out = [0u8; 20];
  for (i, word) in hash.iter().enumerate() {
    out[i * 4..i * 4 + 4].copy_from_slice(&word.to_be_bytes());
  }
  out
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn rfc6455_accept_value() {
    assert_eq!(
      accept_for("dGhlIHNhbXBsZSBub25jZQ=="),
      "s3pPLMBiTxaQ9kYGzzhZRbK+xOo="
    );
  }
}
