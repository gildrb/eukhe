use super::*;

const BASE: u64 = 1_700_000_000_000; // 2023-11-14T22:13:20Z

#[test]
fn parse_one_shot_and_interval_schedules() {
  let (schedule, next) = parse_agent_cron_schedule("in 10m", BASE).unwrap();
  assert_eq!(schedule.kind, ScheduleKind::Once);
  assert_eq!(next, BASE + 600_000);
  let (schedule, next) = parse_agent_cron_schedule("IN 2H", BASE).unwrap();
  assert_eq!(schedule.kind, ScheduleKind::Once);
  assert_eq!(next, BASE + 7_200_000);
  let (schedule, next) = parse_agent_cron_schedule("each 30s", BASE).unwrap();
  assert_eq!(schedule.kind, ScheduleKind::Interval);
  assert_eq!(schedule.interval_ms, Some(30_000));
  assert_eq!(next, BASE + 30_000);
  // Too-short intervals are rejected.
  assert!(parse_agent_cron_schedule("every 5s", BASE)
    .unwrap_err()
    .to_string()
    .contains("at least 10 seconds"));
  assert!(parse_agent_cron_schedule("", BASE).is_err());
  // `at` one-shot.
  let (_, next) = parse_agent_cron_schedule("at 2100-01-01T00:00:00Z", BASE).unwrap();
  assert_eq!(next, 4_102_444_800_000);
  assert!(parse_agent_cron_schedule("at 1999-01-01T00:00:00Z", BASE).is_err());
  // Quoted schedules are unwrapped.
  let (schedule, _) = parse_agent_cron_schedule("'in 10m'", BASE).unwrap();
  assert_eq!(schedule.expression, "in 10m");
}

#[test]
fn cron_expressions_evaluate() {
  // @hourly fires at the next whole hour.
  let (schedule, next) = parse_agent_cron_schedule("@hourly", BASE).unwrap();
  assert_eq!(schedule.kind, ScheduleKind::Cron);
  assert_eq!(schedule.expression, "0 * * * *");
  let (minute, hour, _, _, _) = civil_time(next);
  assert_eq!((minute, hour), (0, 23));
  // Five-field: daily at noon.
  let (_, next) = parse_agent_cron_schedule("0 12 * * *", BASE).unwrap();
  let (minute, hour, _, _, _) = civil_time(next);
  assert_eq!((minute, hour), (0, 12));
  // Lists and steps.
  let (_, next) = parse_agent_cron_schedule("*/15 9-17 * * 1-5", BASE).unwrap();
  let (minute, _, _, _, weekday) = civil_time(next);
  assert_eq!(minute % 15, 0);
  assert!((1..=5).contains(&weekday));
  // Day-of-week 7 matches Sunday.
  let fields = parse_cron_expression("0 0 * * 7").unwrap();
  assert!(matches_cron_fields(4_102_617_600_000, &fields)); // a Sunday
                                                            // Invalid expressions error clearly.
  assert!(parse_agent_cron_schedule("* * * *", BASE).is_err());
  assert!(parse_agent_cron_schedule("60 * * * *", BASE).is_err());
  assert!(parse_agent_cron_schedule("a * * * *", BASE).is_err());
}

#[test]
fn iso_schedule_parsing_rejects_overflow_and_pre_epoch() {
  assert!(parse_iso_millis("2024-1-1T").is_none());
  assert!(parse_iso_millis("2024-1-1Tλ").is_none());
  assert!(parse_iso_millis("999999999999999999999-1-1T00:00:00Z").is_none());
  assert!(parse_iso_millis("2024-1-1T00:00:00+2147483648:00").is_none());
  assert!(parse_iso_millis("2024-1-1T-9223372036854775808:00:00Z").is_none());
  assert!(parse_agent_cron_schedule("at 1969-12-31T23:59:59Z", 0).is_err());
  let (_, next) = parse_agent_cron_schedule("at 2024-1-1T00:00:00", BASE).unwrap();
  assert_eq!(next, 1_704_067_200_000);
}

#[test]
fn next_run_rollover() {
  let (_, next) = parse_agent_cron_schedule("@daily", BASE).unwrap();
  // The schedule after the first run is one day later.
  let schedule = AgentCronSchedule {
    kind: ScheduleKind::Cron,
    expression: "0 0 * * *".to_string(),
    interval_ms: None,
  };
  assert_eq!(
    next_run_at_for_schedule(&schedule, next).unwrap(),
    Some(next + 24 * 60 * ONE_MINUTE_MS)
  );
  // Intervals roll by their delta; once never reruns.
  let interval = AgentCronSchedule {
    kind: ScheduleKind::Interval,
    expression: "every 10m".to_string(),
    interval_ms: Some(600_000),
  };
  assert_eq!(
    next_run_at_for_schedule(&interval, BASE).unwrap(),
    Some(BASE + 600_000)
  );
  let once = AgentCronSchedule {
    kind: ScheduleKind::Once,
    expression: "in 10m".to_string(),
    interval_ms: None,
  };
  assert_eq!(next_run_at_for_schedule(&once, BASE).unwrap(), None);
}

#[test]
fn heartbeat_deferral_rules() {
  let job = |source: JobSource, mode: Option<DeliveryMode>| AgentCronJob {
    id: "j1".to_string(),
    status: JobStatus::Active,
    source,
    runtime_kind: Some("top-level".to_string()),
    delivery_mode: mode,
    active_session_id: "active".to_string(),
    session_id: "session".to_string(),
    session_file: "/s/file.jsonl".to_string(),
    cwd: "/w".to_string(),
    label: None,
    schedule: AgentCronSchedule {
      kind: ScheduleKind::Interval,
      expression: "every 5m".to_string(),
      interval_ms: Some(300_000),
    },
    created_at: String::new(),
    updated_at: String::new(),
    next_run_at: Some("2000-01-01T00:00:00Z".to_string()),
    last_run_at: None,
    last_skipped_at: None,
    run_count: 0,
    prompt: "ping".to_string(),
    last_error: None,
    failure_streak: 0,
  };
  let idle = HeartbeatSessionActivity::default();
  let streaming = HeartbeatSessionActivity {
    is_streaming: true,
    ..Default::default()
  };
  // Non-heartbeat jobs never defer.
  assert!(!should_defer_heartbeat_cron_job(
    &job(JobSource::Cron, None),
    &streaming
  ));
  // A streaming turn takes a heartbeat in either mode: a steer joins
  // the turn, a follow-up queues behind it.
  assert!(!should_defer_heartbeat_cron_job(
    &job(JobSource::Heartbeat, Some(DeliveryMode::Steer)),
    &streaming
  ));
  assert!(!should_defer_heartbeat_cron_job(
    &job(JobSource::Heartbeat, Some(DeliveryMode::FollowUp)),
    &streaming
  ));
  assert!(!should_defer_heartbeat_cron_job(
    &job(JobSource::RlmHeartbeat, Some(DeliveryMode::FollowUp)),
    &streaming
  ));
  // Busy states defer regardless of mode.
  let compacting = HeartbeatSessionActivity {
    is_compacting: true,
    is_streaming: true,
    ..Default::default()
  };
  assert!(should_defer_heartbeat_cron_job(
    &job(JobSource::Heartbeat, Some(DeliveryMode::Steer)),
    &compacting
  ));
  let unfinished = HeartbeatSessionActivity {
    unfinished_action_count: 2,
    ..Default::default()
  };
  assert!(should_defer_heartbeat_cron_job(
    &job(JobSource::RlmHeartbeat, None),
    &unfinished
  ));
  // Idle heartbeats fire.
  assert!(!should_defer_heartbeat_cron_job(
    &job(JobSource::Heartbeat, None),
    &idle
  ));
}

#[test]
fn a_job_formats_as_one_line() {
  let job = AgentCronJob {
    id: "job1".to_string(),
    status: JobStatus::Active,
    source: JobSource::Cron,
    runtime_kind: Some("top-level".to_string()),
    delivery_mode: None,
    active_session_id: "active".to_string(),
    session_id: "session".to_string(),
    session_file: "/s/file.jsonl".to_string(),
    cwd: "/w".to_string(),
    created_at: String::new(),
    updated_at: String::new(),
    label: Some("sweep".to_string()),
    schedule: AgentCronSchedule {
      kind: ScheduleKind::Interval,
      expression: "every 5m".to_string(),
      interval_ms: Some(300_000),
    },
    next_run_at: Some("2000-01-01T00:00:00Z".to_string()),
    last_run_at: None,
    last_skipped_at: None,
    run_count: 3,
    prompt: "keep   working".to_string(),
    last_error: Some("boom".to_string()),
    failure_streak: 0,
  };
  let formatted = format_agent_cron_job(&job);
  assert!(formatted.starts_with("job1 active label=\"sweep\" next=2000-01-01T00:00:00Z"));
  assert!(formatted.contains("runs=3 schedule=\"every 5m\" prompt=\"keep working\" error=boom"));
}
