use super::*;

fn temp_dir() -> (tempfile::TempDir, PathBuf) {
  let dir = tempfile::tempdir().expect("temp dir");
  let path = dir.path().to_path_buf();
  (dir, path)
}

#[test]
fn text_files_embed_in_file_blocks() {
  let (_guard, dir) = temp_dir();
  let file = dir.join("notes.md");
  std::fs::write(&file, "the content").expect("write fixture");
  let processed =
    process_file_arguments(&[file.to_string_lossy().to_string()], &dir, true).expect("process");
  assert_eq!(processed.images, Vec::new());
  assert_eq!(
    processed.text,
    format!(
      "<file name=\"{}\">\nthe content\n</file>\n",
      file.to_string_lossy()
    )
  );
}

#[test]
fn relative_paths_resolve_against_the_cwd() {
  let (_guard, dir) = temp_dir();
  std::fs::write(dir.join("a.txt"), "relative").expect("write fixture");
  let processed = process_file_arguments(&["a.txt".to_string()], &dir, true).expect("process");
  assert!(processed.text.contains("relative"));
  assert!(processed.text.contains(&format!(
    "<file name=\"{}\">",
    dir.join("a.txt").to_string_lossy()
  )));
}

#[test]
fn missing_file_fails_with_the_ts_error() {
  let (_guard, dir) = temp_dir();
  let missing = dir.join("nope.txt").to_string_lossy().to_string();
  let error = process_file_arguments(std::slice::from_ref(&missing), &dir, true).unwrap_err();
  assert_eq!(error.message, format!("Error: File not found: {missing}"));
}

#[test]
fn empty_files_are_skipped() {
  let (_guard, dir) = temp_dir();
  let file = dir.join("empty.txt");
  std::fs::write(&file, "").expect("write fixture");
  let processed =
    process_file_arguments(&[file.to_string_lossy().to_string()], &dir, true).expect("process");
  assert_eq!(processed, ProcessedFiles::default());
}

#[test]
fn images_attach_as_base64_content() {
  let (_guard, dir) = temp_dir();
  // A minimal 1x1 PNG (the magic prefix the sniffer matches).
  let png: &[u8] = &[
    0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D,
  ];
  let file = dir.join("pixel.png");
  std::fs::write(&file, png).expect("write fixture");
  let processed =
    process_file_arguments(&[file.to_string_lossy().to_string()], &dir, true).expect("process");
  assert_eq!(processed.images.len(), 1);
  assert_eq!(processed.images[0].mime_type, "image/png");
  assert!(processed.text.contains(&format!(
    "<file name=\"{}\"></file>",
    file.to_string_lossy()
  )));
}

#[test]
fn oversized_images_under_auto_resize_get_the_omitted_note() {
  let (_guard, dir) = temp_dir();
  // A PNG-magic payload whose base64 exceeds the 4.5MB limit.
  let mut png = vec![0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A];
  png.extend(std::iter::repeat_n(0u8, 4_000_000));
  let file = dir.join("huge.png");
  std::fs::write(&file, &png).expect("write fixture");
  let processed =
    process_file_arguments(&[file.to_string_lossy().to_string()], &dir, true).expect("process");
  assert_eq!(processed.images, Vec::new());
  assert!(processed
    .text
    .contains("[Image omitted: could not be resized below the inline image size limit.]"));
}

#[test]
fn non_utf8_files_embed_lossily() {
  let (_guard, dir) = temp_dir();
  let file = dir.join("blob.bin");
  std::fs::write(&file, [0xff, 0xfe, b'x']).expect("write fixture");
  let processed =
    process_file_arguments(&[file.to_string_lossy().to_string()], &dir, true).expect("process");
  assert!(processed.text.contains('x'));
  assert!(processed.text.contains('\u{fffd}'));
  assert_eq!(processed.images, Vec::new());
}

#[test]
fn auto_resize_off_attaches_the_raw_payload() {
  let (_guard, dir) = temp_dir();
  let mut png = vec![0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A];
  png.extend(std::iter::repeat_n(0u8, 4_000_000));
  let file = dir.join("huge.png");
  std::fs::write(&file, &png).expect("write fixture");
  let processed =
    process_file_arguments(&[file.to_string_lossy().to_string()], &dir, false).expect("process");
  assert_eq!(processed.images.len(), 1);
}
