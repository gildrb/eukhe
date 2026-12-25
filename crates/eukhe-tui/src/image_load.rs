use std::path::Path;

use base64::Engine;

/// The supported attachment mime types (TS `IMAGE_MIME_TYPES`).
pub const SUPPORTED_IMAGE_MIME_TYPES: [&str; 4] =
  ["image/png", "image/jpeg", "image/webp", "image/gif"];

/// How many leading bytes are sniffed for format detection (TS
/// `FILE_TYPE_SNIFF_BYTES`).
const SNIFF_BYTES: usize = 4100;

/// A loaded image attachment: base64 payload plus its detected mime type.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoadedImage {
  pub data: String,
  pub mime_type: String,
}

/// Detect the supported image mime type from leading bytes (the same
/// magic signatures the `file-type` package matches for these formats).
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

/// Detect the supported image mime type of a file, reading only the sniff
/// prefix. `Ok(None)` for a non-image or empty file (TS
/// `detectSupportedImageMimeTypeFromFile`).
///
/// # Errors
///
/// Returns `Err` when the file cannot be opened or its sniff prefix
/// cannot be read (an i/o error, e.g. a missing file or missing
/// permission).
pub fn detect_supported_image_mime_from_path(path: &Path) -> std::io::Result<Option<&'static str>> {
  use std::io::Read;
  let mut file = std::fs::File::open(path)?;
  let mut buffer = vec![0u8; SNIFF_BYTES];
  let read = file.read(&mut buffer)?;
  buffer.truncate(read);
  Ok(detect_supported_image_mime_from_bytes(&buffer))
}

/// Load an image file as an attachment payload. `Ok(None)` when the file
/// is empty or not a supported image (TS `processFileArguments`' image
/// branch treats those as plain text instead; the caller decides).
///
/// # Errors
///
/// Returns `Err` when the file cannot be opened, its prefix read, or its
/// full bytes re-read (an i/o error).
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
