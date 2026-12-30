use super::*;

#[test]
fn base_mime_strips_parameters() {
  assert_eq!(base_mime_type(" image/PNG; charset=utf8 "), "image/png");
}

#[test]
fn supported_type_selection_prefers_png_over_other_images() {
  let types = vec!["text/plain".to_string(), "image/webp".to_string()];
  assert_eq!(
    select_supported_image_mime_type(&types),
    Some("image/webp".to_string())
  );
  let mixed = vec![
    "image/webp".to_string(),
    "image/png".to_string(),
    "image/jpeg".to_string(),
  ];
  assert_eq!(
    select_supported_image_mime_type(&mixed),
    Some("image/png".to_string())
  );
  // An unsupported image type is never selected: it cannot be sent
  // without the converter.
  assert_eq!(
    select_supported_image_mime_type(&["image/bmp".to_string()]),
    None
  );
  assert_eq!(
    select_supported_image_mime_type(&["text/plain".to_string()]),
    None
  );
  assert_eq!(select_supported_image_mime_type(&[]), None);
}

#[test]
fn stdout_lines_trim_and_drop_empty() {
  let stdout = b"image/png\r\ntext/plain\n\n\r\n";
  assert_eq!(stdout_lines(stdout), vec!["image/png", "text/plain"]);
}

#[test]
fn unique_suffix_is_unique() {
  let a = unique_suffix();
  let b = unique_suffix();
  assert_ne!(a, b);
}
