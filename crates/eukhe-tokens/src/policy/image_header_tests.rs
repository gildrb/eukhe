use super::*;

fn encode(bytes: &[u8]) -> String {
  const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
  let mut out = String::new();
  for chunk in bytes.chunks(3) {
    let padded = [
      chunk[0],
      *chunk.get(1).unwrap_or(&0),
      *chunk.get(2).unwrap_or(&0),
    ];
    let n = u32::from_be_bytes([0, padded[0], padded[1], padded[2]]);
    for i in 0..=chunk.len() {
      let index = usize::try_from((n >> (18 - 6 * i)) & 63).expect("six bits");
      out.push(char::from(ALPHABET[index]));
    }
    for _ in chunk.len()..3 {
      out.push('=');
    }
  }
  out
}

fn png(width: u32, height: u32) -> Vec<u8> {
  let mut bytes = PNG_MAGIC.to_vec();
  bytes.extend_from_slice(&13u32.to_be_bytes());
  bytes.extend_from_slice(b"IHDR");
  bytes.extend_from_slice(&width.to_be_bytes());
  bytes.extend_from_slice(&height.to_be_bytes());
  bytes.extend_from_slice(&[8, 6, 0, 0, 0]);
  bytes
}

#[test]
fn decodes_like_node_buffers() {
  assert_eq!(decode_base64_prefix("aGVsbG8=", 100), b"hello");
  assert_eq!(decode_base64_prefix("aGVs\nbG8", 100), b"hello");
  assert_eq!(decode_base64_prefix("-_-_", 100), [0xfb, 0xff, 0xbf]);
  assert_eq!(decode_base64_prefix("aGVsbG8=", 4), b"hel");
  assert_eq!(encode(b"hello"), "aGVsbG8=");
}

#[test]
fn reads_png_sizes() {
  assert_eq!(
    base64_image_size(&encode(&png(1568, 1562))),
    Some(ImageSize {
      width: 1568,
      height: 1562
    })
  );
  assert_eq!(base64_image_size(&encode(&png(0, 10))), None);
  assert_eq!(base64_image_size(""), None);
  assert_eq!(base64_image_size(&encode(PNG_MAGIC)), None);
}

#[test]
fn reads_jpeg_sizes_behind_app_segments() {
  let mut jpeg = vec![0xff, 0xd8];
  // APP0 segment of 16 bytes, then a baseline SOF0.
  jpeg.extend_from_slice(&[0xff, 0xe0, 0x00, 0x10]);
  jpeg.extend_from_slice(&[0; 14]);
  jpeg.extend_from_slice(&[0xff, 0xc0, 0x00, 0x11, 0x08, 0x00, 0x08, 0x04, 0x4c, 0x03]);
  jpeg.extend_from_slice(&[0; 12]);
  assert_eq!(
    base64_image_size(&encode(&jpeg)),
    Some(ImageSize {
      width: 1100,
      height: 8
    })
  );
  // A JPEG cut before its frame header is recognized but unsized.
  assert_eq!(base64_image_size(&encode(&jpeg[..20])), None);
}

#[test]
fn reads_gif_and_webp_sizes() {
  let mut gif = b"GIF89a".to_vec();
  gif.extend_from_slice(&[0x20, 0x03, 0x58, 0x02]);
  assert_eq!(
    base64_image_size(&encode(&gif)),
    Some(ImageSize {
      width: 800,
      height: 600
    })
  );

  let riff = |chunk: &[u8; 4], body: &[u8]| {
    let mut bytes = b"RIFF\0\0\0\0WEBP".to_vec();
    bytes.extend_from_slice(chunk);
    bytes.extend_from_slice(body);
    bytes.resize(30, 0);
    bytes
  };
  // VP8X: 24-bit little-endian sizes minus one at 24 and 27.
  let mut extended = [0u8; 14];
  extended[8..11].copy_from_slice(&[0x1f, 0x06, 0x00]);
  extended[11..14].copy_from_slice(&[0x19, 0x06, 0x00]);
  assert_eq!(
    base64_image_size(&encode(&riff(b"VP8X", &extended))),
    Some(ImageSize {
      width: 1568,
      height: 1562
    })
  );
  // VP8L: 14-bit sizes minus one packed after the 0x2f signature.
  let bits: u32 = 0x061f | (0x0619 << 14); // 1567, 1561
  let mut lossless = [0u8; 9];
  lossless[4] = 0x2f;
  lossless[5..9].copy_from_slice(&bits.to_le_bytes());
  assert_eq!(
    base64_image_size(&encode(&riff(b"VP8L", &lossless))),
    Some(ImageSize {
      width: 1568,
      height: 1562
    })
  );
  // Lossy VP8: 14-bit sizes at 26 and 28.
  let mut lossy = [0u8; 14];
  lossy[10..12].copy_from_slice(&1568u16.to_le_bytes());
  lossy[12..14].copy_from_slice(&1562u16.to_le_bytes());
  assert_eq!(
    base64_image_size(&encode(&riff(b"VP8 ", &lossy))),
    Some(ImageSize {
      width: 1568,
      height: 1562
    })
  );
  assert_eq!(base64_image_size(&encode(b"not an image at all")), None);
}
