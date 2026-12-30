use super::*;
use serde_json::{json, Value};

fn usage(input: u64, output: u64, total: f64) -> Usage {
  serde_json::from_value(json!({
      "input": input, "output": output, "cacheRead": 0, "cacheWrite": 0,
      "totalTokens": input + output,
      "cost": { "input": 0.0, "output": total, "cacheRead": 0.0, "cacheWrite": 0.0, "total": total }
  }))
  .unwrap()
}

fn scan_summary(lines: &[Value]) -> Option<SessionUsageSummary> {
  let mut scan = UsageScan::default();
  for line in lines {
    let text = line.to_string();
    let entry: ScanEntry = serde_json::from_str(&text).unwrap();
    entry.fold_into(&mut scan);
  }
  scan.summary()
}

fn message(id: &str, role: &str, usage: &Value) -> Value {
  json!({ "type": "message", "id": id, "message": { "role": role, "usage": usage } })
}

fn attribution(target: &str, child: Usage, aggregate: Usage) -> Value {
  json!({
      "type": "child_usage_attributed", "targetId": target,
      "childUsage": child, "aggregateUsage": aggregate
  })
}

/// TS `snapshotSessionInfo` on a parent whose child settled twice: the
/// latest aggregate replaces the raw block, every child block
/// accumulates, and the summary subtracts the child spend (the child's
/// own row carries it — no rollup double count).
#[test]
fn latest_aggregate_replaces_raw_and_child_usage_accumulates() {
  let summary = scan_summary(&[
    message(
      "a",
      "assistant",
      &json!({
          "input": 100, "output": 10, "cacheRead": 0, "cacheWrite": 0, "totalTokens": 110,
          "cost": { "input": 0.0, "output": 1.0, "cacheRead": 0.0, "cacheWrite": 0.0, "total": 1.0 }
      }),
    ),
    attribution("a", usage(20, 2, 0.2), usage(120, 12, 1.2)),
    attribution("a", usage(30, 3, 0.3), usage(150, 15, 1.5)),
    message(
      "b",
      "assistant",
      &json!({
          "input": 50, "output": 5, "cacheRead": 0, "cacheWrite": 0, "totalTokens": 55,
          "cost": { "input": 0.0, "output": 0.5, "cacheRead": 0.0, "cacheWrite": 0.0, "total": 0.5 }
      }),
    ),
  ]);
  assert_eq!(
    summary,
    Some(SessionUsageSummary {
      input_tokens: 150,
      output_tokens: 15,
      cost: 1.5
    })
  );
}

/// TS folds an attribution only when its target is already in the map:
/// an attribution ahead of its assistant entry (or aimed at a missing
/// one) contributes nothing.
#[test]
fn attribution_without_a_present_target_folds_nothing() {
  let assistant = message(
    "a",
    "assistant",
    &json!({
        "input": 40, "output": 4, "cacheRead": 0, "cacheWrite": 0, "totalTokens": 44,
        "cost": { "input": 0.0, "output": 0.4, "cacheRead": 0.0, "cacheWrite": 0.0, "total": 0.4 }
    }),
  );
  let orphan = attribution("a", usage(30, 3, 0.3), usage(70, 7, 0.7));
  let ahead_of_target = attribution("z", usage(1, 1, 0.1), usage(41, 5, 0.5));

  let before = scan_summary(&[orphan.clone(), ahead_of_target.clone(), assistant.clone()]);
  let after = scan_summary(&[assistant, orphan, ahead_of_target]);
  assert_eq!(
    before,
    Some(SessionUsageSummary {
      input_tokens: 40,
      output_tokens: 4,
      cost: 0.4
    })
  );
  assert_eq!(
    after,
    Some(SessionUsageSummary {
      input_tokens: 40,
      output_tokens: 4,
      cost: 0.7 - 0.3
    })
  );
}

/// `compaction` and `branch_summary` entries carry the summarization
/// call's own billed usage into the summary.
#[test]
fn summarization_usage_is_added() {
  let summary = scan_summary(&[
    message(
      "a",
      "assistant",
      &json!({
          "input": 100, "output": 10, "cacheRead": 0, "cacheWrite": 0, "totalTokens": 110,
          "cost": { "input": 0.0, "output": 1.0, "cacheRead": 0.0, "cacheWrite": 0.0, "total": 1.0 }
      }),
    ),
    json!({
        "type": "compaction", "id": "c",
        "usage": { "input": 200, "output": 20, "cacheRead": 5, "cacheWrite": 0,
                   "totalTokens": 225,
                   "cost": { "input": 0.1, "output": 0.2, "cacheRead": 0.0, "cacheWrite": 0.0, "total": 0.3 } }
    }),
    json!({
        "type": "branch_summary", "id": "b",
        "usage": { "input": 50, "output": 5, "cacheRead": 0, "cacheWrite": 0,
                   "totalTokens": 55,
                   "cost": { "input": 0.0, "output": 0.1, "cacheRead": 0.0, "cacheWrite": 0.0, "total": 0.1 } }
    }),
  ]);
  assert_eq!(
    summary,
    Some(SessionUsageSummary {
      input_tokens: 355,
      output_tokens: 35,
      cost: 1.0 + (0.3 + 0.1)
    })
  );
}

/// A session with no billable work publishes no usage field at all
/// (TS `sessionUsageSummaryFrom` returns undefined).
#[test]
fn no_billable_work_is_none() {
  assert_eq!(scan_summary(&[]), None);
  assert_eq!(
    scan_summary(&[
      message(
        "u",
        "user",
        &json!({ "input": 10, "output": 0, "cacheRead": 0, "cacheWrite": 0, "totalTokens": 10, "cost": { "input": 0.0, "output": 0.0, "cacheRead": 0.0, "cacheWrite": 0.0, "total": 0.0 } })
      ),
      message(
        "a",
        "assistant",
        &json!({ "input": 0, "output": 0, "cacheRead": 0, "cacheWrite": 0, "totalTokens": 0, "cost": { "input": 0.0, "output": 0.0, "cacheRead": 0.0, "cacheWrite": 0.0, "total": 0.0 } })
      ),
    ]),
    None
  );
}

/// TS `subtractAssistantUsage` clamps at zero to absorb attribution
/// drift (child spend the aggregates never folded).
#[test]
fn child_attribution_drift_clamps_at_zero() {
  let summary = scan_summary(&[
    message(
      "a",
      "assistant",
      &json!({
          "input": 10, "output": 1, "cacheRead": 0, "cacheWrite": 0, "totalTokens": 11,
          "cost": { "input": 0.0, "output": 0.1, "cacheRead": 0.0, "cacheWrite": 0.0, "total": 0.1 }
      }),
    ),
    // Drifted child spend larger than the aggregate folds in.
    attribution("a", usage(900, 90, 0.9), usage(10, 1, 0.1)),
  ]);
  // The clamp drains the session to no billable work at all, so the
  // summary is absent (TS `sessionUsageSummaryFrom` → undefined).
  assert_eq!(summary, None);
}

/// The map keeps first-insertion order so the cost sums stay
/// bit-identical to the TS `Map` fold (a `HashMap` would reorder them).
#[test]
fn cost_sums_follow_insertion_order() {
  let line = |id: &str, cost: f64| {
    message(
      id,
      "assistant",
      &json!({
          "input": 10, "output": 1, "cacheRead": 0, "cacheWrite": 0, "totalTokens": 11,
          "cost": { "input": 0.0, "output": cost, "cacheRead": 0.0, "cacheWrite": 0.0, "total": cost }
      }),
    )
  };
  let summary = scan_summary(&[line("a", 0.1), line("b", 0.2), line("c", 0.3)]);
  let cost = summary.as_ref().map(|summary| summary.cost);
  assert_eq!(cost, Some(0.1 + 0.2 + 0.3));
  assert_eq!(cost, Some(0.600_000_000_000_000_1));
}

/// A persisted partial usage object (`{input, output, totalTokens}`
/// without `cacheRead`/`cacheWrite`/`cost`) folds like TS
/// `JSON.parse`: the message keeps its row and every absent field
/// counts as zero instead of rejecting the whole entry.
#[test]
fn partial_usage_objects_keep_the_row() {
  let summary = scan_summary(&[
    message("u", "user", &json!(null)),
    message(
      "a",
      "assistant",
      &json!({ "input": 5, "output": 1, "totalTokens": 6 }),
    ),
  ]);
  assert_eq!(
    summary,
    Some(SessionUsageSummary {
      input_tokens: 5,
      output_tokens: 1,
      cost: 0.0
    })
  );
}

/// Token totals saturate at `u64::MAX` (JS `Infinity`): persisted
/// overflow must never panic the scan or wrap to an undercount.
#[test]
fn overflowing_usage_saturates_never_panics() {
  let line = |id: &str| {
    message(
      id,
      "assistant",
      &json!({
          "input": u64::MAX, "output": 1, "cacheRead": 0, "cacheWrite": 0,
          "totalTokens": u64::MAX,
          "cost": { "input": 0.0, "output": 0.0, "cacheRead": 0.0, "cacheWrite": 0.0, "total": 0.0 }
      }),
    )
  };
  let summary = scan_summary(&[line("a"), line("b")]);
  assert_eq!(
    summary,
    Some(SessionUsageSummary {
      input_tokens: u64::MAX,
      output_tokens: 2,
      cost: 0.0
    })
  );
}

/// The standalone whole-file scan reads the same fold from disk;
/// unparsable lines contribute nothing.
#[test]
fn read_own_usage_summary_scans_a_file() {
  let dir = std::env::temp_dir().join(format!("session-usage-{}", uuid::Uuid::new_v4()));
  std::fs::create_dir_all(&dir).unwrap();
  let path = dir.join("session.jsonl");
  std::fs::write(
            &path,
            concat!(
                "{\"type\":\"session\",\"id\":\"s\",\"timestamp\":\"2026-09-23T00:00:00.000Z\",\"cwd\":\"/t\"}\n",
                "{\"type\":\"message\",\"id\":\"a\",\"message\":{\"role\":\"assistant\",\"usage\":{\"input\":100,\"output\":10,\"cacheRead\":0,\"cacheWrite\":0,\"totalTokens\":110,\"cost\":{\"input\":0.0,\"output\":1.0,\"cacheRead\":0.0,\"cacheWrite\":0.0,\"total\":1.0}}}}\n",
                "{\"type\":\"child_usage_attributed\",\"targetId\":\"a\",\"childUsage\":{\"input\":30,\"output\":3,\"cacheRead\":0,\"cacheWrite\":0,\"totalTokens\":33,\"cost\":{\"input\":0.0,\"output\":0.3,\"cacheRead\":0.0,\"cacheWrite\":0.0,\"total\":0.3}},\"aggregateUsage\":{\"input\":130,\"output\":13,\"cacheRead\":0,\"cacheWrite\":0,\"totalTokens\":143,\"cost\":{\"input\":0.0,\"output\":1.3,\"cacheRead\":0.0,\"cacheWrite\":0.0,\"total\":1.3}}}\n",
                "not json at all\n",
            ),
        )
        .unwrap();
  assert_eq!(
    read_own_usage_summary(&path),
    Some(SessionUsageSummary {
      input_tokens: 100,
      output_tokens: 10,
      cost: 1.0
    })
  );
  let _ = std::fs::remove_dir_all(&dir);
}

/// The captured-session numeric parity harness (manual run in the gate
/// VM): `SAVED_USAGE_FIXTURE=<captured .jsonl> cargo test --ignored`.
/// The devbox parent fixture (228 entries, six attributions onto one
/// target) pins the whole fold against the TS-computed summary of the
/// same file: own spend only — the attributed child spend (input
/// 50,208 / output 2,929 / $0.0089957) stays on the child rows.
#[test]
#[ignore = "needs a captured session fixture (SAVED_USAGE_FIXTURE)"]
fn captured_session_summary_matches_the_ts_fold() {
  let Some(path) = std::env::var_os("SAVED_USAGE_FIXTURE") else {
    return;
  };
  let summary = read_own_usage_summary(Path::new(&path));
  assert_eq!(
    summary,
    Some(SessionUsageSummary {
      input_tokens: 1_505_509,
      output_tokens: 14_472,
      cost: 0.0
    })
  );
}
