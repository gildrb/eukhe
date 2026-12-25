use super::*;
use crate::agents_view_forest::session_title;
use serde_json::json;

fn roster_entry(agent: &str, status: &str, summary: &Value) -> Value {
  json!({ "agentId": agent, "status": status, "summary": summary })
}

#[test]
fn reconcile_joins_live_and_saved_by_alias() {
  let roster = vec![roster_entry(
    "s1",
    "idle",
    &json!({ "sessionId": "s1", "lifecycle": "live", "activeSessionId": "a1", "sessionFile": "/x/s1.jsonl", "firstMessage": "fix the bug" }),
  )];
  let saved = vec![json!({
      "id": "s1",
      "path": "/x/s1.jsonl",
      "name": "Bug fix",
      "messageCount": 4,
  })];
  let records = reconcile_unified_sessions(&roster, &saved);
  assert_eq!(records.len(), 1);
  assert_eq!(records[0].section, Section::Idle);
  assert_eq!(records[0].identity, "file:/x/s1.jsonl");
  assert_eq!(records[0].search.name, "Bug fix");
  assert_eq!(records[0].search.id, "s1");
  let summary = summary_for_record(&records[0]);
  assert_eq!(summary["firstMessage"], "fix the bug");
  assert_eq!(summary["sessionName"], "Bug fix");
}

/// TS `shouldShowAgentsViewSession`: only live roster rows render -- a
/// message-less top-level draft (lifecycle "draft") never surfaces a
/// roster row, and a message-less subagent worker is live and visible.
#[test]
fn reconcile_hides_draft_roster_rows() {
  let roster = vec![
    roster_entry(
      "draft",
      "idle",
      &json!({
          "sessionId": "draft",
          "lifecycle": "draft",
          "activeSessionId": "d1",
          "sessionFile": "/x/draft.jsonl",
      }),
    ),
    roster_entry(
      "child",
      "idle",
      &json!({
          "sessionId": "child",
          "lifecycle": "live",
          "runtimeKind": "subagent",
          "rlmChildId": "kid",
          "parentSessionPath": "/x/parent.jsonl",
          "messageCount": 0,
      }),
    ),
  ];
  let records = reconcile_unified_sessions(&roster, &[]);
  assert_eq!(records.len(), 1);
  assert_eq!(
    get_str(records[0].daemon.as_ref().unwrap(), "sessionId"),
    Some("child")
  );
}

/// The persisted thinking level reaches the rendered summary both ways:
/// the saved catalog row fills a live summary that lost its level, and a
/// saved-only record carries it directly (TS renders "model:level" for
/// every session kind; `session_model` shows it whenever present).
#[test]
fn summary_merges_the_saved_thinking_level() {
  // The live roster row lost its level (a passivated or restarted
  // worker); the saved catalog row carries the persisted one.
  let roster = vec![roster_entry(
    "s1",
    "idle",
    &json!({
        "sessionId": "s1", "lifecycle": "live", "activeSessionId": "a1",
        "sessionFile": "/x/s1.jsonl",
        "model": { "id": "mock-1", "provider": "battery" },
    }),
  )];
  let saved = vec![json!({
      "id": "s1",
      "path": "/x/s1.jsonl",
      "model": { "provider": "battery", "modelId": "mock-1" },
      "thinkingLevel": "high",
      "messageCount": 2,
  })];
  let records = reconcile_unified_sessions(&roster, &saved);
  let summary = summary_for_record(&records[0]);
  assert_eq!(summary["thinkingLevel"], json!("high"));
  // The live summary's own level wins over the saved one.
  let roster_with_level = vec![roster_entry(
    "s1",
    "idle",
    &json!({
        "sessionId": "s1", "lifecycle": "live", "activeSessionId": "a1",
        "sessionFile": "/x/s1.jsonl",
        "model": { "id": "mock-1", "provider": "battery" },
        "thinkingLevel": "medium",
    }),
  )];
  let records = reconcile_unified_sessions(&roster_with_level, &saved);
  let summary = summary_for_record(&records[0]);
  assert_eq!(summary["thinkingLevel"], json!("medium"));

  // A saved-only record synthesizes its summary with the level.
  let saved_only = vec![json!({
      "id": "s2",
      "path": "/x/s2.jsonl",
      "model": { "provider": "battery", "modelId": "mock-1" },
      "thinkingLevel": "high",
      "messageCount": 3,
  })];
  let records = reconcile_unified_sessions(&[], &saved_only);
  let summary = summary_for_record(&records[0]);
  assert_eq!(summary["thinkingLevel"], json!("high"));
  // And the rendered Model column shows "model:level".
  assert_eq!(
    crate::agents_view_forest::session_model(&summary),
    "mock-1:high"
  );
  // A saved row without a level stays bare.
  let bare = vec![json!({ "id": "s3", "path": "/x/s3.jsonl", "messageCount": 3 })];
  let records = reconcile_unified_sessions(&[], &bare);
  assert!(summary_for_record(&records[0])
    .get("thinkingLevel")
    .is_none());
}

#[test]
fn saved_only_rows_are_inactive_and_survive_the_empty_filter() {
  let saved = vec![json!({
      "id": "s2",
      "path": "/x/s2.jsonl",
      "firstMessage": "hello world",
      "messageCount": 3,
  })];
  let records = reconcile_unified_sessions(&[], &saved);
  assert_eq!(records[0].section, Section::Inactive);
  let filtered = filter_empty_sessions(&records, &[]);
  assert_eq!(filtered.len(), 1);
  // An empty unnamed saved row hides unless it is preserved.
  let empty = vec![json!({ "id": "s3", "path": "/x/s3.jsonl", "messageCount": 0 })];
  let records = reconcile_unified_sessions(&[], &empty);
  assert_eq!(filter_empty_sessions(&records, &[]).len(), 0);
  assert_eq!(filter_empty_sessions(&records, &["s3"]).len(), 1);
}

#[test]
fn inactive_test_artifacts_are_filtered_unless_preserved() {
  let saved = vec![
    json!({
        "id": "temp",
        "path": "/x/temp.jsonl",
        "cwd": "/tmp/.tmpabc123",
        "firstMessage": "run tests",
        "messageCount": 2,
    }),
    json!({
        "id": "mac-temp",
        "path": "/x/mac-temp.jsonl",
        "cwd": "/var/folders/ab/cd/T/.tmpXYZ",
        "firstMessage": "run tests",
        "messageCount": 2,
    }),
    json!({
        "id": "faux",
        "path": "/x/faux.jsonl",
        "cwd": "/work/repo",
        "model": { "provider": "faux", "modelId": "faux-1" },
        "firstMessage": "test",
        "messageCount": 2,
    }),
    json!({
        "id": "real",
        "path": "/x/real.jsonl",
        "cwd": "/work/repo",
        "model": { "provider": "anthropic", "modelId": "claude" },
        "firstMessage": "real work",
        "messageCount": 2,
    }),
  ];
  let records = reconcile_unified_sessions(&[], &saved);
  let filtered = filter_empty_sessions(&records, &[]);
  let identities: Vec<&str> = filtered
    .iter()
    .map(|record| record.identity.as_str())
    .collect();
  assert_eq!(identities, vec!["file:/x/real.jsonl"]);
  // The view's anchor stays visible even when it is a test artifact.
  let anchored = filter_empty_sessions(&records, &["temp"]);
  assert!(anchored
    .iter()
    .any(|record| record.identity == "file:/x/temp.jsonl"));
}

#[test]
fn rows_sort_by_section_then_recency() {
  let roster = vec![
    roster_entry(
      "idle-old",
      "idle",
      &json!({ "sessionId": "i", "lifecycle": "live", "created": "2024-01-01T00:00:00.000Z" }),
    ),
    roster_entry(
      "run",
      "running",
      &json!({ "sessionId": "r", "lifecycle": "live" }),
    ),
  ];
  let saved = vec![json!({
      "id": "arch",
      "path": "/x/arch.jsonl",
      "firstMessage": "old chat",
      "messageCount": 2,
  })];
  let records = reconcile_unified_sessions(&roster, &saved);
  let rows = crate::agents_view_forest::build_rows::<std::collections::hash_map::RandomState>(
    &records,
    None,
    &std::collections::HashSet::default(),
    &std::collections::HashSet::default(),
    &std::collections::HashMap::default(),
    None,
  );
  assert_eq!(rows[0].section, Section::Running);
  assert_eq!(rows[1].section, Section::Idle);
  assert_eq!(rows[2].section, Section::Inactive);
  assert_eq!(rows[2].model, "-");
}

#[test]
fn search_matches_the_restricted_corpus_case_insensitively() {
  let saved = vec![json!({
      "id": "sess-alpha",
      "path": "/x/alpha.jsonl",
      "name": "RoSTER worker",
      "firstMessage": "deploy the Gateway",
      "allMessagesText": "the gateway probe returned 503 twice",
      "cwd": "/home/u/API-server",
      "parentSessionPath": "/x/parent.jsonl",
  })];
  let records = reconcile_unified_sessions(&[], &saved);
  let targets = &records[0].search;
  for query in ["alpha", "roster", "ROSTER", "api-server", "sess-al"] {
    let parsed = parse_search_query(query);
    assert!(
      score_search(targets, &parsed).is_some(),
      "query {query:?} should match the restricted corpus"
    );
  }
  // Partial words need the fuzzy path on the name (ordered
  // subsequence).
  assert!(score_search(targets, &parse_search_query("rtwr")).is_some());
  // Content fields are gone from the picker: first messages, the
  // capped transcript, and file paths never match.
  for query in [
    "deploy the gateway",
    "GATEWAY PROBE",
    "gateway deploy finished",
    "alpha.jsonl",
    "parent.jsonl",
    "503",
    "zebra",
  ] {
    let parsed = parse_search_query(query);
    assert!(
      score_search(targets, &parsed).is_none(),
      "query {query:?} must not match content or path fields"
    );
  }
}

#[test]
fn merged_records_take_the_live_name() {
  // A merged record: live daemon summary plus saved enrichment.
  let roster = vec![roster_entry(
    "s1",
    "idle",
    &json!({
        "sessionId": "s1",
        "lifecycle": "live",
        "activeSessionId": "a1",
        "sessionFile": "/x/s1.jsonl",
        "sessionName": "tuned retry policy",
        "cwd": "/work/retry",
    }),
  )];
  let saved = vec![json!({
      "id": "s1",
      "path": "/x/s1.jsonl",
      "name": "stale catalog name",
      "allMessagesText": "we bumped the backoff ceiling to 30s",
  })];
  let records = reconcile_unified_sessions(&roster, &saved);
  assert_eq!(records.len(), 1);
  // Daemon data wins for the merged targets; the saved transcript
  // stays out of the corpus.
  assert_eq!(records[0].search.name, "tuned retry policy");
  assert_eq!(records[0].search.id, "s1");
  assert_eq!(records[0].search.cwd, "/work/retry");
  assert!(score_search(&records[0].search, &parse_search_query("retry")).is_some());
  assert!(score_search(&records[0].search, &parse_search_query("backoff")).is_none());
}

#[test]
fn search_retains_the_ancestors_of_a_match() {
  let saved = vec![
    json!({
        "id": "parent",
        "path": "/x/parent.jsonl",
        "name": "root agent",
        "firstMessage": "orchestrate",
        "messageCount": 1,
    }),
    json!({
        "id": "child",
        "path": "/x/child.jsonl",
        "parentSessionPath": "/x/parent.jsonl",
        "name": "child agent",
        "firstMessage": "find the fibonacci bug",
        "messageCount": 1,
    }),
  ];
  // "child" hits the child row's NAME (the corpus no longer
  // carries first messages), and the parent stays as its ancestor.
  let records = reconcile_unified_sessions(&[], &saved);
  let filtered = filter_unified_sessions(&records, &parse_search_query("child"));
  let titles: Vec<&str> = filtered
    .iter()
    .map(|record| {
      get_str(record.saved.as_ref().unwrap_or(&Value::Null), "name").unwrap_or_default()
    })
    .collect();
  assert_eq!(titles, vec!["root agent", "child agent"]);
  // An unrelated query matches nothing, and the parent alone matches
  // only its own query.
  assert_eq!(
    filter_unified_sessions(&records, &parse_search_query("zebra")).len(),
    0
  );
  let parent_only = filter_unified_sessions(&records, &parse_search_query("root"));
  assert_eq!(parent_only.len(), 1);
  assert_eq!(
    get_str(parent_only[0].saved.as_ref().unwrap(), "name"),
    Some("root agent")
  );
}

#[test]
fn title_prefers_name_then_first_message() {
  let named = json!({ "sessionId": "s1", "sessionName": "  My  session ", "cwd": "/a/b" });
  assert_eq!(session_title(&named), "My session");
  let from_cwd = json!({ "sessionId": "s1", "cwd": "/a/b" });
  assert_eq!(session_title(&from_cwd), "b");
  let bare = json!({ "sessionId": "s1" });
  assert_eq!(session_title(&bare), "s1");
}

#[test]
fn relative_age_buckets() {
  // Base: 2025-01-01T00:00:00Z.
  let base = 1_735_689_600u64;
  let iso = |seconds: i64, minutes: i64| {
    // The days-from-civil algorithm in reverse: 2025-01-01 plus
    // (seconds, minutes) offsets is still within January 2025.
    let total = base as i64 + seconds + minutes * 60;
    let days = total.div_euclid(86_400);
    let secs_of_day = total.rem_euclid(86_400);
    let (year, month, day) = civil_test(days);
    format!(
      "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}.000Z",
      secs_of_day / 3600,
      (secs_of_day % 3600) / 60,
      secs_of_day % 60
    )
  };
  let now = base * 1000;
  assert_eq!(relative_age(Some(&iso(-30, 0)), now), "30s");
  assert_eq!(relative_age(Some(&iso(0, -5)), now), "5m");
  assert_eq!(relative_age(Some(&iso(0, -3 * 60)), now), "3h");
  assert_eq!(relative_age(Some(&iso(0, -30 * 60 * 24)), now), "30d");
  assert_eq!(relative_age(None, now), "");
}

/// Civil date from days since epoch (test-side oracle: the same Hinnant
/// algorithm the parser uses, so a round-trip pins the bucketing).
fn civil_test(days: i64) -> (i64, u32, u32) {
  let z = days + 719_468;
  let era = z.div_euclid(146_097);
  let doe = z.rem_euclid(146_097);
  let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
  let y = yoe + era * 400;
  let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
  let mp = (5 * doy + 2) / 153;
  let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
  let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
  (if m <= 2 { y + 1 } else { y }, m, d)
}

#[test]
fn layout_legend_and_details() {
  let roster = vec![roster_entry(
    "s1",
    "running",
    &json!({
        "sessionId": "s1",
        "lifecycle": "live",
        "usage": { "cost": 1.5 },
    }),
  )];
  let records = reconcile_unified_sessions(&roster, &[]);
  let rows = crate::agents_view_forest::build_rows::<std::collections::hash_map::RandomState>(
    &records,
    None,
    &std::collections::HashSet::default(),
    &std::collections::HashSet::default(),
    &std::collections::HashMap::default(),
    None,
  );
  let layout = build_layout(&rows, 120);
  assert!(layout.legend.contains("Session"));
  assert!(layout.legend.contains("Model"));
  assert!(layout.legend.contains("Cost"));
  assert_eq!(layout.details["session:s1"].trim_end(), "$1.50");
}

#[test]
fn saved_only_age_reads_modified_first_and_falls_back_to_created() {
  let now = now_ms();
  let iso = |ms: i64| {
    let total = ms.div_euclid(1000);
    let days = total.div_euclid(86_400);
    let secs_of_day = total.rem_euclid(86_400);
    let (year, month, day) = civil_test(days);
    format!(
      "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}.000Z",
      secs_of_day / 3600,
      (secs_of_day % 3600) / 60,
      secs_of_day % 60
    )
  };
  let created_days_ago = iso(now as i64 - 3 * 86_400_000);
  let modified_minutes_ago = iso(now as i64 - 5 * 60_000);
  let saved = vec![json!({
      "id": "old-record",
      "path": "/x/old-record.jsonl",
      "firstMessage": "old task",
      "messageCount": 2,
      "created": created_days_ago,
      "modified": modified_minutes_ago,
  })];
  let records = reconcile_unified_sessions(&[], &saved);
  let rows = crate::agents_view_forest::build_rows::<std::collections::hash_map::RandomState>(
    &records,
    None,
    &std::collections::HashSet::default(),
    &std::collections::HashSet::default(),
    &std::collections::HashMap::default(),
    None,
  );
  let age = rows
    .iter()
    .find(|row| row.identity.contains("old-record"))
    .map_or_else(
      || {
        panic!(
          "no row for the old record, identities: {:?}",
          rows.iter().map(|row| &row.identity).collect::<Vec<_>>()
        )
      },
      |row| row.age.clone(),
    );
  assert_eq!(age, "5m");
}

#[test]
fn an_unnamed_sessions_prompt_derived_title_matches() {
  let roster = vec![roster_entry(
    "hey",
    "idle",
    &json!({
        "sessionId": "hey-01", "lifecycle": "live",
        "sessionFile": "/x/hey-01.jsonl",
        "firstMessage": "hey",
    }),
  )];
  let records = reconcile_unified_sessions(&roster, &[]);
  assert_eq!(records[0].search.name, "hey");
  for query in ["hey", "HEY", "Hey"] {
    let filtered = filter_unified_sessions(&records, &parse_search_query(query));
    assert_eq!(
      filtered.len(),
      1,
      "{query:?} finds the prompt-derived title"
    );
    assert!(
      filtered[0].search_score.is_some(),
      "{query:?} carries a match score"
    );
  }
}

#[test]
fn placeholder_first_message_falls_through_the_title_ladder() {
  let roster = vec![roster_entry(
    "placeholder",
    "idle",
    &json!({
        "sessionId": "placeholder-01", "lifecycle": "live",
        "sessionFile": "/x/placeholder-01.jsonl",
        "firstMessage": "(no messages)",
        "cwd": "/work/fallback",
    }),
  )];
  let records = reconcile_unified_sessions(&roster, &[]);
  assert_eq!(records[0].search.name, "fallback");
  assert_eq!(session_title(&summary_for_record(&records[0])), "fallback");
}

#[test]
fn long_first_prompts_enter_only_the_visible_title_head() {
  let prompt = format!(
    "fix the agents view search{}",
    " and then also check the queue lane backoff ceiling because CI is red".repeat(3)
  );
  let roster = vec![roster_entry(
    "sprawl",
    "idle",
    &json!({
        "sessionId": "sprawl-01", "lifecycle": "live",
        "sessionFile": "/x/sprawl-01.jsonl",
        "firstMessage": prompt,
        "cwd": "/work/ops",
    }),
  )];
  let records = reconcile_unified_sessions(&roster, &[]);
  let title = session_title(&summary_for_record(&records[0]));
  let visible = truncate_text(&title, SESSION_TITLE_MAX_CELLS);
  assert_eq!(records[0].search.name, visible);
  // The visible head matches...
  assert!(
    score_search(
      &records[0].search,
      &parse_search_query("agents view search")
    )
    .is_some(),
    "the visible title head matches"
  );
  // ...text the column cannot display never does.
  for query in ["backoff ceiling", "queue lane", "CI is red"] {
    assert!(
      score_search(&records[0].search, &parse_search_query(query)).is_none(),
      "{query:?} lives past the column clip and must not match"
    );
  }
}

#[test]
fn the_corpus_name_is_the_sessions_column_title() {
  // Every row shape: the name target equals the title the SESSION
  // column renders, clipped to the column's cap.
  let roster = vec![
    roster_entry(
      "named",
      "idle",
      &json!({
          "sessionId": "named-01", "lifecycle": "live",
          "sessionFile": "/x/named-01.jsonl",
          "sessionName": "gateway worker",
      }),
    ),
    roster_entry(
      "prompted",
      "idle",
      &json!({
          "sessionId": "prompted-01", "lifecycle": "live",
          "sessionFile": "/x/prompted-01.jsonl",
          "firstMessage": "deploy the gateway now",
      }),
    ),
    roster_entry(
      "bare",
      "idle",
      &json!({
          "sessionId": "bare-01", "lifecycle": "live",
          "sessionFile": "/x/bare-01.jsonl",
          "cwd": "/work/gateway",
      }),
    ),
  ];
  let saved = vec![json!({
      "id": "archived-01", "path": "/x/archived-01.jsonl",
      "firstMessage": "orchestrate the fleet", "messageCount": 2,
  })];
  let records = reconcile_unified_sessions(&roster, &saved);
  // The explicit name, the prompt-derived title, the cwd-basename
  // fallback, and the archived row's prompt-derived title.
  assert_eq!(records[0].search.name, "gateway worker");
  assert_eq!(records[1].search.name, "deploy the gateway now");
  assert_eq!(records[2].search.name, "gateway");
  assert_eq!(records[3].search.name, "orchestrate the fleet");
  for record in &records {
    let title = session_title(&summary_for_record(record));
    assert_eq!(
      record.search.name,
      truncate_text(&title, SESSION_TITLE_MAX_CELLS),
      "the corpus equals the SESSION column's title"
    );
  }
}

#[test]
fn a_named_sessions_first_message_stays_out_of_the_corpus() {
  let roster = vec![roster_entry(
    "named",
    "idle",
    &json!({
        "sessionId": "named-01", "lifecycle": "live",
        "sessionFile": "/x/named-01.jsonl",
        "sessionName": "gateway worker",
        "firstMessage": "deploy the gateway and then chase the flaky backoff in CI",
        "cwd": "/work/gateway",
    }),
  )];
  let records = reconcile_unified_sessions(&roster, &[]);
  assert_eq!(records[0].search.name, "gateway worker");
  assert!(
    score_search(&records[0].search, &parse_search_query("gateway")).is_some(),
    "the name still matches"
  );
  for query in ["deploy", "backoff", "flaky"] {
    assert!(
      score_search(&records[0].search, &parse_search_query(query)).is_none(),
      "{query:?} lives in the first prompt, not the displayed title"
    );
  }
}
