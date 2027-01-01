mod preview;
pub(crate) use preview::Previews;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ImageDimensions {
  pub width_px: u32,
  pub height_px: u32,
}

const KITTY_PREFIX: &str = "\x1b_G";
const ITERM2_PREFIX: &str = "\x1b]1337;File=";

pub fn is_image_line(line: &str) -> bool {
  line.contains(KITTY_PREFIX) || line.contains(ITERM2_PREFIX)
}

fn png_dimensions(bytes: &[u8]) -> Option<ImageDimensions> {
  if bytes.len() < 24 {
    return None;
  }
  if bytes[0] != 0x89 || bytes[1] != 0x50 || bytes[2] != 0x4e || bytes[3] != 0x47 {
    return None;
  }
  let width = u32::from_be_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]);
  let height = u32::from_be_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]);
  Some(ImageDimensions {
    width_px: width,
    height_px: height,
  })
}

fn jpeg_dimensions(bytes: &[u8]) -> Option<ImageDimensions> {
  use std::cmp::min;
  if bytes.len() < 2 {
    return None;
  }
  if bytes[0] != 0xff || bytes[1] != 0xd8 {
    return None;
  }
  let mut offset = 2usize;
  while offset + 9 < bytes.len() {
    if bytes[offset] != 0xff {
      offset += 1;
      continue;
    }
    let marker = bytes[offset + 1];
    if (0xc0..=0xc2).contains(&marker) {
      let height = u16::from_be_bytes([bytes[offset + 5], bytes[offset + 6]]);
      let width = u16::from_be_bytes([bytes[offset + 7], bytes[offset + 8]]);
      return Some(ImageDimensions {
        width_px: u32::from(width),
        height_px: u32::from(height),
      });
    }
    if offset + 3 >= bytes.len() {
      return None;
    }
    let length = u16::from_be_bytes([bytes[offset + 2], bytes[offset + 3]]);
    if length < 2 {
      return None;
    }
    offset = min(offset + 2 + length as usize, bytes.len());
  }
  None
}

fn gif_dimensions(bytes: &[u8]) -> Option<ImageDimensions> {
  if bytes.len() < 10 {
    return None;
  }
  let signature = &bytes[..6];
  if signature != b"GIF87a" && signature != b"GIF89a" {
    return None;
  }
  let width = u16::from_le_bytes([bytes[6], bytes[7]]);
  let height = u16::from_le_bytes([bytes[8], bytes[9]]);
  Some(ImageDimensions {
    width_px: u32::from(width),
    height_px: u32::from(height),
  })
}

fn webp_dimensions(bytes: &[u8]) -> Option<ImageDimensions> {
  if bytes.len() < 30 {
    return None;
  }
  if &bytes[..4] != b"RIFF" || &bytes[8..12] != b"WEBP" {
    return None;
  }
  let chunk = &bytes[12..16];
  if chunk == b"VP8 " {
    let width = u16::from_le_bytes([bytes[26], bytes[27]]) & 0x3fff;
    let height = u16::from_le_bytes([bytes[28], bytes[29]]) & 0x3fff;
    Some(ImageDimensions {
      width_px: u32::from(width),
      height_px: u32::from(height),
    })
  } else if chunk == b"VP8L" {
    if bytes.len() < 25 {
      return None;
    }
    let bits = u32::from_le_bytes([bytes[21], bytes[22], bytes[23], bytes[24]]);
    let width = (bits & 0x3fff) + 1;
    let height = ((bits >> 14) & 0x3fff) + 1;
    Some(ImageDimensions {
      width_px: width,
      height_px: height,
    })
  } else if chunk == b"VP8X" {
    let width = (u32::from(bytes[24]) | u32::from(bytes[25]) << 8 | u32::from(bytes[26]) << 16) + 1;
    let height =
      (u32::from(bytes[27]) | u32::from(bytes[28]) << 8 | u32::from(bytes[29]) << 16) + 1;
    Some(ImageDimensions {
      width_px: width,
      height_px: height,
    })
  } else {
    None
  }
}

pub const IMAGE_DIMENSIONS_PREFIX_BYTES: usize = 1024;

pub fn get_image_dimensions_prefix(
  base64_data: &str,
  mime_type: &str,
  max_decoded_bytes: usize,
) -> Option<ImageDimensions> {
  use base64::Engine;
  let window = base64_data.trim_start();
  let take = (max_decoded_bytes.div_ceil(3) * 4).min(window.len());
  let window = window.get(..take)?.trim_end();
  let aligned = window.len() - window.len() % 4;
  let prefix = window.get(..aligned)?;
  let bytes = base64::engine::general_purpose::STANDARD
    .decode(prefix)
    .ok()?;
  match mime_type {
    "image/png" => png_dimensions(&bytes),
    "image/jpeg" => jpeg_dimensions(&bytes),
    "image/gif" => gif_dimensions(&bytes),
    "image/webp" => webp_dimensions(&bytes),
    _ => None,
  }
}

pub fn image_fallback(
  mime_type: &str,
  dimensions: Option<ImageDimensions>,
  filename: Option<&str>,
) -> String {
  let mut parts: Vec<String> = Vec::new();
  if let Some(filename) = filename {
    parts.push(filename.to_string());
  }
  parts.push(format!("[{mime_type}]"));
  if let Some(dimensions) = dimensions {
    parts.push(format!("{}x{}", dimensions.width_px, dimensions.height_px));
  }
  format!("[Image: {}]", parts.join(" "))
}

#[cfg(test)]
mod tests;
