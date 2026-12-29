use super::*;
use base64::Engine;

fn tiny_png(width: u32, height: u32) -> String {
  let mut bytes = vec![0x89, b'P', b'N', b'G'];
  bytes.extend(vec![0u8; 12]); // length + IHDR tag
  bytes.extend(width.to_be_bytes());
  bytes.extend(height.to_be_bytes());
  base64::engine::general_purpose::STANDARD.encode(bytes)
}

#[test]
fn png_dimensions_parse_from_payload() {
  let data = tiny_png(64, 32);
  assert_eq!(
    get_image_dimensions_prefix(&data, "image/png", IMAGE_DIMENSIONS_PREFIX_BYTES),
    Some(ImageDimensions {
      width_px: 64,
      height_px: 32
    })
  );
  assert_eq!(
    get_image_dimensions_prefix(&data, "image/jpeg", IMAGE_DIMENSIONS_PREFIX_BYTES),
    None
  );
  assert_eq!(
    get_image_dimensions_prefix("!!!", "image/png", IMAGE_DIMENSIONS_PREFIX_BYTES),
    None
  );
}

#[test]
fn jpeg_dimensions_parse_from_sof_marker() {
  let mut bytes = vec![0xff, 0xd8, 0xff, 0xe0, 0x00, 0x10];
  bytes.extend(*b"JFIF");
  bytes.extend(vec![0u8; 12]); // APP0 body
  bytes.extend([0xff, 0xc0, 0x00, 0x11, 0x08]); // SOF0
  bytes.extend(720u16.to_be_bytes()); // height
  bytes.extend(1080u16.to_be_bytes()); // width
  bytes.extend(vec![0u8; 8]); // SOF payload tail: the scan needs
                              // `offset + 9 < len`, so the frame must
                              // not end right after the width
  let data = base64::engine::general_purpose::STANDARD.encode(bytes);
  assert_eq!(
    get_image_dimensions_prefix(&data, "image/jpeg", IMAGE_DIMENSIONS_PREFIX_BYTES),
    Some(ImageDimensions {
      width_px: 1080,
      height_px: 720
    })
  );
}

#[test]
fn gif_and_webp_dimensions_parse() {
  let mut gif = b"GIF89a".to_vec();
  gif.extend(32u16.to_le_bytes());
  gif.extend(16u16.to_le_bytes());
  let data = base64::engine::general_purpose::STANDARD.encode(gif);
  assert_eq!(
    get_image_dimensions_prefix(&data, "image/gif", IMAGE_DIMENSIONS_PREFIX_BYTES),
    Some(ImageDimensions {
      width_px: 32,
      height_px: 16
    })
  );

  let mut webp = b"RIFF".to_vec();
  webp.extend([0x24, 0x00, 0x00, 0x00]); // size
  webp.extend(b"WEBPVP8X");
  webp.extend(vec![0u8; 14]); // VP8X size + flags + canvas minus-1
  webp[24] = 0x63; // width - 1 = 99
  webp[27] = 0x4f; // height - 1 = 79
  let data = base64::engine::general_purpose::STANDARD.encode(webp);
  assert_eq!(
    get_image_dimensions_prefix(&data, "image/webp", IMAGE_DIMENSIONS_PREFIX_BYTES),
    Some(ImageDimensions {
      width_px: 100,
      height_px: 80
    })
  );
}

#[test]
fn the_prefix_read_stays_bounded_around_whitespace_padding() {
  let padded = format!("{}{}", tiny_png(64, 32), " ".repeat(1 << 20));
  assert_eq!(
    get_image_dimensions_prefix(&padded, "image/png", IMAGE_DIMENSIONS_PREFIX_BYTES),
    Some(ImageDimensions {
      width_px: 64,
      height_px: 32
    })
  );
  // A small payload with a trailing line return: the window's own
  // trim drops it and the decode still succeeds.
  let newline = format!("{}\n", tiny_png(64, 32));
  assert_eq!(
    get_image_dimensions_prefix(&newline, "image/png", IMAGE_DIMENSIONS_PREFIX_BYTES),
    Some(ImageDimensions {
      width_px: 64,
      height_px: 32
    })
  );
  // Whitespace-only payloads report no dimensions.
  assert_eq!(
    get_image_dimensions_prefix(
      &" ".repeat(4096),
      "image/png",
      IMAGE_DIMENSIONS_PREFIX_BYTES
    ),
    None
  );
}

#[test]
fn the_prefix_read_never_touches_the_payload_past_the_budget() {
  let header = tiny_png(640, 480);
  let poisoned = format!("{header}{}{}", "A".repeat(4096), "!".repeat(64));
  assert_eq!(
    get_image_dimensions_prefix(&poisoned, "image/png", IMAGE_DIMENSIONS_PREFIX_BYTES),
    Some(ImageDimensions {
      width_px: 640,
      height_px: 480
    })
  );
  assert_eq!(get_image_dimensions_prefix(&header, "image/png", 12), None);
}

#[test]
fn fallback_text_shapes() {
  assert_eq!(
    image_fallback("image/png", None, None),
    "[Image: [image/png]]"
  );
  assert_eq!(
    image_fallback(
      "image/png",
      Some(ImageDimensions {
        width_px: 800,
        height_px: 600
      }),
      None
    ),
    "[Image: [image/png] 800x600]"
  );
  assert_eq!(
    image_fallback(
      "image/png",
      Some(ImageDimensions {
        width_px: 8,
        height_px: 6
      }),
      Some("shot.png")
    ),
    "[Image: shot.png [image/png] 8x6]"
  );
}

#[test]
fn is_image_line_detects_both_protocols() {
  assert!(is_image_line("\x1b_Ga=T;QUJD\x1b\\"));
  assert!(is_image_line("\x1b[3A\x1b_Ga=T;QUJD\x1b\\"));
  assert!(is_image_line("\x1b]1337;File=inline=1:QQ\x07"));
  assert!(!is_image_line("plain row"));
}
