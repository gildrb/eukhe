use super::*;

#[test]
fn png_dimensions_parsed() {
  // Minimal PNG header with IHDR 2x3.
  let mut b = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
  b.extend_from_slice(&[0, 0, 0, 13]);
  b.extend_from_slice(b"IHDR");
  b.extend_from_slice(&2u32.to_be_bytes());
  b.extend_from_slice(&3u32.to_be_bytes());
  b.extend_from_slice(&[8, 6, 0, 0, 0]);
  let data = base64::engine::general_purpose::STANDARD.encode(&b);
  assert_eq!(
    get_image_dimensions_prefix(&data, "image/png", IMAGE_DIMENSIONS_PREFIX_BYTES),
    Some(ImageDimensions {
      width_px: 2,
      height_px: 3
    })
  );
}
