use super::{EventClass, LogLevel};

#[test]
fn event_class_round_trips_kebab_words() {
  let known = EventClass::parse("command-failure");
  assert_eq!(known, EventClass::CommandFailure);
  assert_eq!(
    serde_json::to_string(&known).expect("serialize"),
    "\"command-failure\""
  );
  let unknown = EventClass::parse("worker-freeze");
  assert_eq!(unknown, EventClass::Other("worker-freeze".to_owned()));
  assert_eq!(
    serde_json::to_string(&unknown).expect("serialize"),
    "\"worker-freeze\""
  );
}

#[test]
fn log_level_round_trips_known_and_unknown_words() {
  let known = LogLevel::parse("error");
  assert_eq!(known, LogLevel::Error);
  assert_eq!(known.as_str(), "error");
  let unknown = LogLevel::parse("trace");
  assert_eq!(unknown, LogLevel::Other("trace".to_owned()));
  assert_eq!(unknown.as_str(), "trace");
}
