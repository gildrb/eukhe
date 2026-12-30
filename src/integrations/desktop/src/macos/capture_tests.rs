use super::*;

#[test]
fn translucent_pixels_get_straight_alpha_and_opaque_ones_stay() {
  assert_eq!(
    unpremultiply(vec![10, 20, 30, 255, 64, 32, 0, 128, 9, 9, 9, 0]),
    [10, 20, 30, 255, 128, 64, 0, 128, 9, 9, 9, 0]
  );
}
