use super::*;

fn png(width: u32, height: u32) -> Vec<u8> {
  let mut bytes = PNG_SIGNATURE.to_vec();
  bytes.extend_from_slice(&13u32.to_be_bytes());
  bytes.extend_from_slice(b"IHDR");
  bytes.extend_from_slice(&width.to_be_bytes());
  bytes.extend_from_slice(&height.to_be_bytes());
  bytes.extend_from_slice(&[8, 6, 0, 0, 0]);
  bytes
}

/// SOI, an APP0 segment, then a baseline frame of `width`x`height`.
fn jpeg(width: u16, height: u16) -> Vec<u8> {
  let mut bytes = vec![
    0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x04, 0x4A, 0x46, 0xFF, 0xC0, 0x00, 0x11, 8,
  ];
  bytes.extend_from_slice(&height.to_be_bytes());
  bytes.extend_from_slice(&width.to_be_bytes());
  bytes.extend_from_slice(&[3, 1, 0x22, 0, 2, 0x11, 1, 3, 0x11, 1]);
  bytes
}

#[test]
fn png_and_jpeg_headers_give_format_and_size() {
  assert_eq!(
    [
      sniff(&png(1440, 900)),
      sniff(&jpeg(1568, 980)),
      sniff(&png(0, 900)),
      sniff(&png(1440, 900)[..20]),
      sniff(b"GIF89a\x01\x00\x01\x00"),
      sniff(&[0xFF, 0xD8, 0xFF, 0xD9]),
    ],
    [
      Some((ImageFormat::Png, 1440, 900)),
      Some((ImageFormat::Jpeg, 1568, 980)),
      None,
      None,
      None,
      None,
    ]
  );
}
