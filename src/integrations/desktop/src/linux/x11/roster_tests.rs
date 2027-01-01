use super::*;

#[test]
fn popups_sit_above_panels_above_windows() {
  let panel = layer(Kind::Utility, false);
  assert!(layer(Kind::Normal, false) < panel);
  assert!(panel < layer(Kind::Normal, true));
  assert!(alpha(Some(0)) < 0.01);
  assert!((alpha(None) - 1.0).abs() < f64::EPSILON);
}
