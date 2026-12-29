use super::*;

/// The `Set` a valid instruction parses to, as (schedule, instruction, delivery mode).
fn parsed_set(input: &str) -> (String, String, Option<&'static str>) {
  match parse_heartbeat_command(input).unwrap() {
    ParsedHeartbeatCommand::Set {
      schedule,
      instruction,
      delivery_mode,
    } => (schedule, instruction, delivery_mode),
    other => panic!("expected set for {input:?}, got {other:?}"),
  }
}

fn set(
  schedule: &str,
  instruction: &str,
  delivery_mode: Option<&'static str>,
) -> (String, String, Option<&'static str>) {
  (schedule.to_string(), instruction.to_string(), delivery_mode)
}

#[test]
fn heartbeat_command_parses_the_subcommands() {
  use ParsedHeartbeatCommand::*;
  assert_eq!(parse_heartbeat_command("status").unwrap(), Status);
  assert_eq!(parse_heartbeat_command("/heartbeat").unwrap(), Status);
  assert_eq!(
    parse_heartbeat_command("/heartbeat status").unwrap(),
    Status
  );
  assert_eq!(parse_heartbeat_command("/heartbeat pause").unwrap(), Pause);
  assert_eq!(
    parse_heartbeat_command("/heartbeat resume").unwrap(),
    Resume
  );
  assert_eq!(parse_heartbeat_command("/heartbeat stop").unwrap(), Clear);
  assert_eq!(parse_heartbeat_command("/heartbeat clear").unwrap(), Clear);
}

#[test]
fn heartbeat_command_parses_the_schedule_forms() {
  // Bare instruction uses the default schedule.
  assert_eq!(
    parsed_set("/heartbeat check the build"),
    set("every 5m", "check the build", None)
  );
  // --every with bare and quoted values.
  assert_eq!(
    parsed_set("/heartbeat --every 10m keep going"),
    set("every 10m", "keep going", None)
  );
  assert_eq!(
    parsed_set("/heartbeat --every=\"15 m\" watch things"),
    set("every 15 m", "watch things", None)
  );
  // Leading schedule form, as the command hint advertises it.
  assert_eq!(
    parsed_set("/heartbeat every 2h sweep logs"),
    set("every 2h", "sweep logs", None)
  );
  assert_eq!(
    parsed_set("every 1m say hi"),
    set("every 1m", "say hi", None)
  );
  assert_eq!(
    parsed_set("every 1m --follow-up say hi"),
    set("every 1m", "say hi", Some("follow_up"))
  );
}

#[test]
fn heartbeat_command_parses_the_delivery_flags() {
  // Leading, trailing, and --deliver forms.
  for (input, mode) in [
    ("/heartbeat --steer --every 5m ping", "steer"),
    ("/heartbeat --every 5m ping --follow-up", "follow_up"),
    ("/heartbeat --deliver=steer --every 5m ping", "steer"),
    (
      "/heartbeat --deliver follow_up --every 5m ping",
      "follow_up",
    ),
  ] {
    assert_eq!(
      parsed_set(input),
      set("every 5m", "ping", Some(mode)),
      "{input}"
    );
  }
}

#[test]
fn heartbeat_command_rejects_like_the_ts_command() {
  // Missing instruction and a bad delivery mode are the TS errors.
  for (input, error) in [
    ("/heartbeat --every 10m", USAGE),
    ("/heartbeat every 1m", USAGE),
    ("/heartbeat --deliver loud ping", INVALID_DELIVERY),
  ] {
    assert_eq!(
      parse_heartbeat_command(input).unwrap_err().to_string(),
      error,
      "{input}"
    );
  }
}

#[test]
fn heartbeat_schedules_normalize() {
  assert_eq!(normalize_heartbeat_schedule(None), "every 5m");
  assert_eq!(normalize_heartbeat_schedule(Some("  ")), "every 5m");
  assert_eq!(normalize_heartbeat_schedule(Some("10m")), "every 10m");
  assert_eq!(
    normalize_heartbeat_schedule(Some("90 seconds")),
    "every 90 seconds"
  );
  assert_eq!(normalize_heartbeat_schedule(Some("* * * * *")), "* * * * *");
}
