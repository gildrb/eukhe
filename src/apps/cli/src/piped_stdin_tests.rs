use super::*;

#[test]
fn idle_timeout_resolves_from_the_env_like_ts() {
  assert_eq!(resolve_stdin_idle_timeout_ms(None), 250);
  assert_eq!(resolve_stdin_idle_timeout_ms(Some("")), 250);
  assert_eq!(resolve_stdin_idle_timeout_ms(Some("junk")), 250);
  assert_eq!(resolve_stdin_idle_timeout_ms(Some("-5")), 250);
  assert_eq!(resolve_stdin_idle_timeout_ms(Some("0")), 0);
  assert_eq!(resolve_stdin_idle_timeout_ms(Some("1200")), 1200);
  assert_eq!(resolve_stdin_idle_timeout_ms(Some("999999")), 30_000);
}

#[test]
fn collect_drains_until_eof() {
  let (sender, receiver) = std::sync::mpsc::channel();
  for chunk in [b"one ".to_vec(), b"two".to_vec()] {
    sender.send(chunk).expect("send");
  }
  drop(sender);
  let (data, idle_expired) = collect_from(&receiver, 5000);
  assert_eq!(data, b"one two");
  assert!(!idle_expired);
}

#[test]
fn collect_gives_up_after_the_idle_window() {
  let (sender, receiver) = std::sync::mpsc::channel();
  sender.send(b"first".to_vec()).expect("send");
  // The producer stays open but silent: the window expires.
  let (data, idle_expired) = collect_from(&receiver, 30);
  assert_eq!(data, b"first");
  assert!(idle_expired);
}

#[test]
fn a_live_producer_resets_the_window() {
  let (sender, receiver) = std::sync::mpsc::channel();
  let producer = std::thread::spawn(move || {
    for tick in 0..4 {
      std::thread::sleep(Duration::from_millis(20));
      if sender.send(vec![b'0' + tick as u8]).is_err() {
        return;
      }
    }
  });
  // Chunks every 20ms keep the 60ms window alive across the run.
  let (data, idle_expired) = collect_from(&receiver, 60);
  assert!(!idle_expired);
  assert_eq!(data, b"0123");
  producer.join().expect("producer finished");
}
