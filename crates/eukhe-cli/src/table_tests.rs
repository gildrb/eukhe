use super::*;

#[test]
fn pad_end_pads_to_width() {
  assert_eq!(pad_end("yes", 6), "yes   ");
  assert_eq!(pad_end("images", 6), "images");
}
