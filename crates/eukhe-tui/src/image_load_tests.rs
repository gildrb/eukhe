use super::*;

fn temp_image(name: &str, bytes: &[u8]) -> std::path::PathBuf {
  let dir = tempfile::tempdir().unwrap();
  let path = dir.path().join(name);
  std::fs::write(&path, bytes).unwrap();
  // Leak the dir: the tempdir guard would drop the file on scope
  // exit; keep the path alive for the assertion lifetime instead.
  std::mem::forget(dir);
  path
}

#[test]
fn sniffs_each_supported_format_from_magic_bytes() {
  assert_eq!(
    detect_supported_image_mime_from_bytes(&[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a]),
    Some("image/png")
  );
  assert_eq!(
    detect_supported_image_mime_from_bytes(&[0xff, 0xd8, 0xff, 0xe0]),
    Some("image/jpeg")
  );
  assert_eq!(
    detect_supported_image_mime_from_bytes(b"GIF89a\x01\x02"),
    Some("image/gif")
  );
  let mut webp = b"RIFF".to_vec();
  webp.extend_from_slice(&[0, 0, 0, 0]);
  webp.extend_from_slice(b"WEBPVP8 ");
  assert_eq!(
    detect_supported_image_mime_from_bytes(&webp),
    Some("image/webp")
  );
  assert_eq!(detect_supported_image_mime_from_bytes(b"hello"), None);
  assert_eq!(detect_supported_image_mime_from_bytes(b""), None);
}

#[test]
fn sniff_ignores_extensions_and_reads_only_the_prefix() {
  let png = temp_image("notes.png", b"this is not an image at all");
  assert_eq!(
    detect_supported_image_mime_from_path(&png).unwrap(),
    None,
    "content, not the name, decides"
  );
  let jpeg = temp_image("photo.txt", &[0xff, 0xd8, 0xff, 0xe0, 0, 0]);
  assert_eq!(
    detect_supported_image_mime_from_path(&jpeg).unwrap(),
    Some("image/jpeg")
  );
}

#[test]
fn loads_supported_images_as_base64_attachments() {
  let gif = temp_image("a.gif", b"GIF89a\x02\x00\x01\x00");
  let loaded = load_image_from_path(&gif).unwrap().expect("image");
  assert_eq!(loaded.mime_type, "image/gif");
  assert_eq!(
    loaded.data,
    base64::engine::general_purpose::STANDARD.encode(b"GIF89a\x02\x00\x01\x00")
  );
  let text = temp_image("a.txt", b"just text");
  assert_eq!(load_image_from_path(&text).unwrap(), None);
  let empty = temp_image("a.png", b"");
  assert_eq!(load_image_from_path(&empty).unwrap(), None);
}

#[test]
fn missing_file_is_an_error_not_none() {
  assert!(detect_supported_image_mime_from_path(Path::new("/nonexistent/x.png")).is_err());
}
