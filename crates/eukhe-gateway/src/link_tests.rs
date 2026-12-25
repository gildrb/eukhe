use super::*;

#[test]
fn the_core_decides_the_reconnect_wait() {
  assert_eq!(
    [
      reconnect_delay(None),
      reconnect_delay(Some(Duration::from_millis(250))),
      reconnect_delay(Some(Duration::from_secs(8))),
    ],
    [
      Duration::from_millis(250),
      Duration::from_millis(500),
      Duration::from_secs(10),
    ]
  );
}
