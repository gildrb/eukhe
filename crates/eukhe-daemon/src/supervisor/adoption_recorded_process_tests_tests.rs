use super::recorded_process_alive;

#[test]
fn unobservable_start_id_keeps_live_tombstone_owned_by_recorded_pid() {
  assert!(recorded_process_alive(Some(true), Some("original"), None));
  assert!(recorded_process_alive(None, Some("original"), None));
  assert!(recorded_process_alive(Some(true), None, None));
  assert!(recorded_process_alive(
    Some(true),
    Some("original"),
    Some("original")
  ));
  assert!(!recorded_process_alive(
    Some(true),
    Some("original"),
    Some("recycled")
  ));
  assert!(!recorded_process_alive(Some(false), Some("original"), None));
}
