use super::*;

fn event(kind: u32, keycode: i64, source_pid: i64, user_data: i64) -> TapEvent {
  TapEvent {
    kind,
    keycode,
    flags: 0,
    source_pid,
    user_data,
    target_pid: 42,
  }
}

#[test]
fn only_the_users_own_escape_stops_a_takeover() {
  assert!(physical_escape(&event(KEY_DOWN, ESCAPE, 0, 0)));
  // Posted by a process, or tagged as this backend's own.
  assert!(!physical_escape(&event(KEY_DOWN, ESCAPE, 77, 0)));
  assert!(!physical_escape(&event(KEY_DOWN, ESCAPE, 0, SYNTHETIC_TAG)));
  assert!(!physical_escape(&event(KEY_DOWN, 0, 0, 0)));
}

#[test]
fn a_physical_press_counts_for_the_app_it_went_to() {
  assert_eq!(target(&event(LEFT_MOUSE_DOWN, 0, 0, 0)), Some(Pid(42)));
  let mut unrouted = event(KEY_DOWN, 0, 0, 0);
  unrouted.target_pid = 0;
  assert_eq!(target(&unrouted), None);
}
