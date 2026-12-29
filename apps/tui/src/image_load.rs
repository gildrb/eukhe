use std::path::Path;

use base64::Engine;

pub const SUPPORTED_IMAGE_MIME_TYPES: [&str; 4] =
  ["image/png", "image/jpeg", "image/webp", "image/gif"];

const SNIFF_BYTES: usize = 4100;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoadedImage {
  pub data: String,
  pub mime_type: String,
}

#[must_use]
pub fn detect_supported_image_mime_from_bytes(bytes: &[u8]) -> Option<&'static str> {
  if bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a]) {
    return Some("image/png");
  }
  if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
    return Some("image/jpeg");
  }
  if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
    return Some("image/gif");
  }
  if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
    return Some("image/webp");
  }
  None
}

/// # Errors
pub fn detect_supported_image_mime_from_path(path: &Path) -> std::io::Result<Option<&'static str>> {
  use std::io::Read;
  let mut file = std::fs::File::open(path)?;
  let mut buffer = vec![0u8; SNIFF_BYTES];
  let read = file.read(&mut buffer)?;
  buffer.truncate(read);
  Ok(detect_supported_image_mime_from_bytes(&buffer))
}

/// # Errors
pub fn load_image_from_path(path: &Path) -> std::io::Result<Option<LoadedImage>> {
  let Some(mime_type) = detect_supported_image_mime_from_path(path)? else {
    return Ok(None);
  };
  let bytes = std::fs::read(path)?;
  if bytes.is_empty() {
    return Ok(None);
  }
  Ok(Some(LoadedImage {
    data: base64::engine::general_purpose::STANDARD.encode(bytes),
    mime_type: mime_type.to_string(),
  }))
}

#[cfg(test)]
#[path = "image_load_tests.rs"]
mod tests;
