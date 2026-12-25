use super::image::ImageSize;

/// Enough decoded bytes to reach a JPEG SOF marker behind typical EXIF/ICC
/// segments; PNG/GIF/WebP need only the first 30 bytes. A multiple of 4 so
/// the base64 slice decodes cleanly: `4 * ceil(64 KiB / 3)`.
const HEADER_BASE64_CHARS: usize = 4 * (64 * 1024usize).div_ceil(3);

/// Pixel size read from the header of base64-encoded image data; `None`
/// when the data is empty, not a PNG/JPEG/GIF/WebP, or its header carries
/// no non-zero size.
#[must_use]
pub fn base64_image_size(base64: &str) -> Option<ImageSize> {
  let header = decode_base64_prefix(base64, HEADER_BASE64_CHARS);
  parse_image_size(&header).and_then(ImageSize::nonempty)
}

/// Decodes the first `max_chars` characters of `input` the way Node's
/// `Buffer.from(…, "base64")` does: the standard and URL-safe alphabets,
/// other characters (whitespace) skipped, decoding stopped at the first
/// `=`, and a trailing partial byte dropped.
fn decode_base64_prefix(input: &str, max_chars: usize) -> Vec<u8> {
  let mut out = Vec::with_capacity(input.len().min(max_chars) * 3 / 4);
  let mut bits: u32 = 0;
  let mut bit_count = 0;
  for byte in input.bytes().take(max_chars) {
    let sextet = match byte {
      b'A'..=b'Z' => byte - b'A',
      b'a'..=b'z' => byte - b'a' + 26,
      b'0'..=b'9' => byte - b'0' + 52,
      b'+' | b'-' => 62,
      b'/' | b'_' => 63,
      b'=' => break,
      _ => continue,
    };
    bits = (bits << 6) | u32::from(sextet);
    bit_count += 6;
    if bit_count >= 8 {
      bit_count -= 8;
      #[allow(clippy::cast_possible_truncation)] // masked to the low eight bits
      out.push(((bits >> bit_count) & 0xff) as u8);
      bits &= (1 << bit_count) - 1;
    }
  }
  out
}

const PNG_MAGIC: &[u8] = &[0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a];
const JPEG_MAGIC: &[u8] = &[0xff, 0xd8, 0xff];

fn magic_equals(header: &[u8], offset: usize, magic: &[u8]) -> bool {
  header.get(offset..offset + magic.len()) == Some(magic)
}

fn u16_be(header: &[u8], offset: usize) -> u16 {
  u16::from_be_bytes([header[offset], header[offset + 1]])
}

fn u16_le(header: &[u8], offset: usize) -> u16 {
  u16::from_le_bytes([header[offset], header[offset + 1]])
}

fn u32_be(header: &[u8], offset: usize) -> u32 {
  u32::from_be_bytes([
    header[offset],
    header[offset + 1],
    header[offset + 2],
    header[offset + 3],
  ])
}

fn u32_le(header: &[u8], offset: usize) -> u32 {
  u32::from_le_bytes([
    header[offset],
    header[offset + 1],
    header[offset + 2],
    header[offset + 3],
  ])
}

fn u24_le(header: &[u8], offset: usize) -> u32 {
  u32::from_le_bytes([header[offset], header[offset + 1], header[offset + 2], 0])
}

/// JPEG magic already matched. Walk segments until the first frame.
fn parse_jpeg(header: &[u8]) -> Option<ImageSize> {
  let mut remaining = header.get(2..)?;
  while let Some(marker_start) = remaining.iter().position(|&byte| byte == 0xff) {
    remaining = &remaining[marker_start + 1..];
    let marker_end = remaining.iter().position(|&byte| byte != 0xff)?;
    let marker = remaining[marker_end];
    remaining = &remaining[marker_end + 1..];
    if matches!(marker, 0xd8 | 0xd9 | 0x01 | 0xd0..=0xd7) {
      continue;
    }
    let segment_length = usize::from(u16::from_be_bytes(*remaining.first_chunk()?));
    if segment_length < 2 {
      break;
    }
    let start_of_frame = matches!(marker, 0xc0..=0xcf) && !matches!(marker, 0xc4 | 0xc8 | 0xcc);
    if start_of_frame {
      let frame = remaining.get(..8)?;
      return Some(ImageSize {
        height: u32::from(u16_be(frame, 3)),
        width: u32::from(u16_be(frame, 5)),
      });
    }
    remaining = remaining.get(segment_length..)?;
  }
  None
}

/// The magic prefixes are disjoint. A short header, like an unrecognized
/// format, provides neither dimension.
fn parse_image_size(header: &[u8]) -> Option<ImageSize> {
  if header.starts_with(PNG_MAGIC) {
    return (header.len() >= 26 && magic_equals(header, 12, b"IHDR")).then(|| ImageSize {
      width: u32_be(header, 16),
      height: u32_be(header, 20),
    });
  }
  if header.starts_with(JPEG_MAGIC) {
    return parse_jpeg(header);
  }
  if header.starts_with(b"GIF87a") || header.starts_with(b"GIF89a") {
    return (header.len() >= 10).then(|| ImageSize {
      width: u32::from(u16_le(header, 6)),
      height: u32::from(u16_le(header, 8)),
    });
  }
  if header.len() < 30 || !header.starts_with(b"RIFF") || !magic_equals(header, 8, b"WEBP") {
    return None;
  }
  match &header[12..16] {
    b"VP8X" => Some(ImageSize {
      width: u24_le(header, 24) + 1,
      height: u24_le(header, 27) + 1,
    }),
    b"VP8L" => {
      let bits = u32_le(header, 21);
      Some(ImageSize {
        width: (bits & 0x3fff) + 1,
        height: ((bits >> 14) & 0x3fff) + 1,
      })
    }
    b"VP8 " => Some(ImageSize {
      width: u32::from(u16_le(header, 26) & 0x3fff),
      height: u32::from(u16_le(header, 28) & 0x3fff),
    }),
    _ => None,
  }
}

#[cfg(test)]
#[path = "image_header_tests.rs"]
mod tests;
