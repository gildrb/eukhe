use super::*;

/// The core is reached: red quantizes to the cube's red, white is
/// light, index 1 is the ANSI-16 maroon.
#[test]
fn the_core_answers() {
  assert_eq!(
    (to256([255, 0, 0]), light([255, 255, 255]), ansi256(1)),
    (196, true, [128, 0, 0])
  );
}
