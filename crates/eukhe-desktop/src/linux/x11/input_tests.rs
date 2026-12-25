use super::*;

#[test]
fn scroll_lines_become_detents_of_the_matching_buttons() {
  assert_eq!(detents(0, 3), [(5, 3), (7, 0)]);
  assert_eq!(detents(-2, -1), [(4, 1), (6, 2)]);
  assert_eq!(detents(0, 1_000), [(5, MAX_DETENTS), (7, 0)]);
}

#[test]
fn points_round_into_root_coordinates() {
  assert_eq!(root_point(GlobalPoint { x: 10.4, y: 20.6 }), Ok((10, 21)));
  assert!(root_point(GlobalPoint {
    x: f64::NAN,
    y: 0.0
  })
  .is_err());
  assert!(root_point(GlobalPoint {
    x: 70_000.0,
    y: 0.0
  })
  .is_err());
}
