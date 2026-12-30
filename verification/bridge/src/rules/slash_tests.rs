use super::*;

/// The suggestion comes from the compiled core: a swapped pair finds
/// its command, a far name finds none.
#[test]
fn the_core_suggests_the_nearest_command() {
  let candidates = ["new", "model", "compact"];
  assert_eq!(
    [
      suggestion("modle", &candidates),
      suggestion("zzzzzz", &candidates)
    ],
    [Some("model"), None]
  );
}
