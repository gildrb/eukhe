use super::*;

#[test]
fn popups_sit_above_panels_above_windows() {
  assert_eq!(layer(Kind::Normal, false), 0);
  assert_eq!(layer(Kind::Utility, false), 3);
  assert_eq!(layer(Kind::Normal, true), 101);
  assert!(alpha(Some(0)) < 0.01);
  assert!((alpha(None) - 1.0).abs() < f64::EPSILON);
}
