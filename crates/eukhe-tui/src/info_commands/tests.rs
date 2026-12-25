use super::*;

fn plain(rows: &[ClientLine]) -> Vec<String> {
  rows
    .iter()
    .map(|row| row.iter().map(|span| span.text.as_str()).collect())
    .collect()
}

fn json(text: &str) -> Value {
  serde_json::from_str(text).expect("fixture json")
}

#[test]
fn system_prompt_header_counts_utf16_units() {
  let rows = plain(&system_prompt_header_rows("héllo \u{1f44d}"));
  assert_eq!(rows, vec!["System Prompt (8 chars)"]);
}

#[test]
fn system_prompt_body_splits_source_lines() {
  assert_eq!(
    plain(&system_prompt_body_rows("a\n\nb")),
    vec!["a", "", "b"]
  );
}

#[test]
fn changelog_missing_file_is_the_empty_state() {
  assert_eq!(
    changelog_markdown(std::path::Path::new("/no/such/CHANGELOG.md")),
    "No changelog entries found."
  );
}

#[test]
fn changelog_parses_and_orders_newest_first() {
  let dir = tempfile::tempdir().expect("tempdir");
  let path = dir.path().join("CHANGELOG.md");
  std::fs::write(
        &path,
        "# Changelog\n\nintro before any version is dropped\n\n## [0.9.4] - 2026-09-01\n\n- Older entry.\n\n## Unreleased\n\ndropped: no version\n\n## [0.9.5] - 2026-09-15\n\n- Newer entry.\n- Second line.\n",
    )
    .expect("write changelog");
  assert_eq!(
        changelog_markdown(&path),
        "## [0.9.5] - 2026-09-15\n\n- Newer entry.\n- Second line.\n\n## [0.9.4] - 2026-09-01\n\n- Older entry."
    );
}

#[test]
fn context_tree_shows_per_model_costs_across_a_switch() {
  let tree = json(
    r#"{
                "id": "root", "label": "switched session", "status": "active",
                "model": {"provider": "anthropic", "id": "claude-opus-4-6"},
                "ownUsage": {"input": 105500, "output": 3800, "cacheRead": 110000,
                             "cacheWrite": 104000, "totalTokens": 221700,
                             "cost": {"total": 1.2175}},
                "ownUsageByModel": [
                    {"provider": "openai", "id": "gpt-5.6-sol",
                     "ownUsage": {"input": 100000, "output": 2000, "cacheRead": 0,
                                  "cacheWrite": 0, "totalTokens": 1200,
                                  "cost": {"total": 0.44}}},
                    {"provider": "anthropic", "id": "claude-opus-4-6",
                     "ownUsage": {"input": 5500, "output": 1800, "cacheRead": 110000,
                                  "cacheWrite": 104000, "totalTokens": 220500,
                                  "cost": {"total": 0.7775}}}
                ],
                "contextUsage": {"tokens": 221000, "contextWindow": 1000000,
                                 "percent": 22.1},
                "children": [
                    {"id": "sub-1", "label": "scan the pricing tables", "status": "done",
                     "model": {"provider": "local-inference", "id": "internal/glm-5.3-fast"},
                     "ownUsage": {"input": 1000, "output": 400, "cacheRead": 0,
                                  "cacheWrite": 0, "totalTokens": 1400,
                                  "cost": {"total": 0.023}},
                     "ownUsageByModel": [
                        {"provider": "local-inference", "id": "internal/glm-5.3-fast",
                         "ownUsage": {"input": 1000, "output": 400, "cacheRead": 0,
                                      "cacheWrite": 0, "totalTokens": 1400,
                                      "cost": {"total": 0.023}}}
                     ],
                     "children": []}
                ]
            }"#,
  );
  assert_eq!(
    plain(&context_tree_rows(&tree, 120, ContextTreeScope::Collapsed)),
    vec![
      "Context",
      "",
      "Model: anthropic/claude-opus-4-6",
      "",
      "  agent                         model            tokens   cost  context",
      "* switched session              claude-opus-4-6    323k  $1.22  ##........ 22% (221k/1.0M)",
      "`- ok scan the pricing tables   glm-5.3-fast       1.4k  $0.02  -",
      "",
      "Total: 325k tokens - $1.24 across 2 agents",
      "",
      "Tokens",
      "Input: 106,500",
      "Output: 4,200",
      "Cache Read: 110,000",
      "Cache Write: 104,000",
      "Total: 324,700",
      "",
      "Cost",
      "Total: $1.2405",
      "anthropic/claude-opus-4-6: $0.7775",
      "openai/gpt-5.6-sol: $0.4400",
      "local-inference/internal/glm-5.3-fast: $0.0230",
      "",
      "Context",
      "Current: 221,000 / 1,000,000 (22.1%)",
    ]
  );
}

#[test]
fn context_bar_color_follows_the_percent() {
  let tree = json(
    r#"{
                "id": "root", "label": "main", "status": "active",
                "ownUsage": {"input": 1, "output": 0, "cacheRead": 0,
                             "cacheWrite": 0, "cost": {"total": 0}},
                "contextUsage": {"tokens": 90, "contextWindow": 100, "percent": 85.0},
                "children": []
            }"#,
  );
  let rows = context_tree_rows(&tree, 120, ContextTreeScope::Collapsed);
  let bar = rows[3]
    .iter()
    .find(|span| span.text.contains('#'))
    .expect("the bar cell");
  assert_eq!(bar.color, Some(ThemeColor::Warning));
}

#[test]
fn context_tree_collapses_over_the_budget_to_top_usage_rows() {
  let tree = json(
    r#"{
                "id": "root", "label": "fleet lead", "status": "active",
                "model": {"provider": "local-inference", "id": "z-ai/glm-5.3"},
                "ownUsage": {"input": 90000, "output": 9000, "cacheRead": 0,
                             "cacheWrite": 1000, "cost": {"total": 0.9}},
                "totalUsage": {"input": 131300, "output": 9000, "cacheRead": 0,
                               "cacheWrite": 1000, "cost": {"total": 1.313}},
                "contextUsage": {"tokens": 100000, "contextWindow": 200000,
                                 "percent": 50.0},
                "children": [
                    {"id": "worker-01", "label": "worker-01", "status": "done",
                     "ownUsage": {"input": 1200, "output": 0, "cacheRead": 0,
                                  "cacheWrite": 0, "cost": {"total": 0.012}},
                     "totalUsage": {"input": 1200, "output": 0, "cacheRead": 0,
                                   "cacheWrite": 0, "cost": {"total": 0.012}},
                     "children": []},
                    {"id": "worker-02", "label": "worker-02", "status": "done",
                     "ownUsage": {"input": 3000, "output": 0, "cacheRead": 0,
                                  "cacheWrite": 0, "cost": {"total": 0.03}},
                     "totalUsage": {"input": 3000, "output": 0, "cacheRead": 0,
                                   "cacheWrite": 0, "cost": {"total": 0.03}},
                     "children": []},
                    {"id": "worker-03", "label": "worker-03", "status": "done",
                     "ownUsage": {"input": 500, "output": 0, "cacheRead": 0,
                                  "cacheWrite": 0, "cost": {"total": 0.005}},
                     "totalUsage": {"input": 500, "output": 0, "cacheRead": 0,
                                   "cacheWrite": 0, "cost": {"total": 0.005}},
                     "children": []},
                    {"id": "worker-04", "label": "worker-04", "status": "done",
                     "ownUsage": {"input": 2400, "output": 0, "cacheRead": 0,
                                  "cacheWrite": 0, "cost": {"total": 0.024}},
                     "totalUsage": {"input": 2400, "output": 0, "cacheRead": 0,
                                   "cacheWrite": 0, "cost": {"total": 0.024}},
                     "children": []},
                    {"id": "worker-05", "label": "worker-05", "status": "done",
                     "ownUsage": {"input": 900, "output": 0, "cacheRead": 0,
                                  "cacheWrite": 0, "cost": {"total": 0.009}},
                     "totalUsage": {"input": 900, "output": 0, "cacheRead": 0,
                                   "cacheWrite": 0, "cost": {"total": 0.009}},
                     "children": []},
                    {"id": "worker-06", "label": "worker-06", "status": "running",
                     "ownUsage": {"input": 6000, "output": 0, "cacheRead": 0,
                                  "cacheWrite": 0, "cost": {"total": 0.06}},
                     "totalUsage": {"input": 6000, "output": 0, "cacheRead": 0,
                                   "cacheWrite": 0, "cost": {"total": 0.06}},
                     "children": []},
                    {"id": "worker-07", "label": "worker-07", "status": "done",
                     "ownUsage": {"input": 100, "output": 0, "cacheRead": 0,
                                  "cacheWrite": 0, "cost": {"total": 0.001}},
                     "totalUsage": {"input": 100, "output": 0, "cacheRead": 0,
                                   "cacheWrite": 0, "cost": {"total": 0.001}},
                     "children": []},
                    {"id": "worker-08", "label": "worker-08", "status": "done",
                     "ownUsage": {"input": 4200, "output": 0, "cacheRead": 0,
                                  "cacheWrite": 0, "cost": {"total": 0.042}},
                     "totalUsage": {"input": 4200, "output": 0, "cacheRead": 0,
                                   "cacheWrite": 0, "cost": {"total": 0.042}},
                     "children": []},
                    {"id": "worker-09", "label": "worker-09", "status": "done",
                     "ownUsage": {"input": 800, "output": 0, "cacheRead": 0,
                                  "cacheWrite": 0, "cost": {"total": 0.008}},
                     "totalUsage": {"input": 800, "output": 0, "cacheRead": 0,
                                   "cacheWrite": 0, "cost": {"total": 0.008}},
                     "children": []},
                    {"id": "worker-10", "label": "worker-10", "status": "done",
                     "ownUsage": {"input": 1500, "output": 0, "cacheRead": 0,
                                  "cacheWrite": 0, "cost": {"total": 0.015}},
                     "totalUsage": {"input": 1500, "output": 0, "cacheRead": 0,
                                   "cacheWrite": 0, "cost": {"total": 0.015}},
                     "children": []},
                    {"id": "worker-11", "label": "worker-11", "status": "done",
                     "ownUsage": {"input": 700, "output": 0, "cacheRead": 0,
                                  "cacheWrite": 0, "cost": {"total": 0.007}},
                     "totalUsage": {"input": 700, "output": 0, "cacheRead": 0,
                                   "cacheWrite": 0, "cost": {"total": 0.007}},
                     "children": []},
                    {"id": "worker-12", "label": "worker-12", "status": "done",
                     "model": {"provider": "local-inference", "id": "glm-5.3-fast"},
                     "ownUsage": {"input": 20000, "output": 0, "cacheRead": 0,
                                  "cacheWrite": 0, "cost": {"total": 0.2}},
                     "totalUsage": {"input": 20000, "output": 0, "cacheRead": 0,
                                   "cacheWrite": 0, "cost": {"total": 0.2}},
                     "children": []}
                ]
            }"#,
  );
  assert_eq!(
    plain(&context_tree_rows(&tree, 120, ContextTreeScope::Collapsed)),
    vec![
      "Context",
      "",
      "Model: local-inference/z-ai/glm-5.3",
      "",
      "  agent             model         tokens   cost  context",
      "* fleet lead        glm-5.3         100k  $0.90  #####..... 50% (100k/200k)",
      "`- ok worker-12     glm-5.3-fast     20k  $0.20  -",
      "|- > worker-06      -               6.0k  $0.06  -",
      "|- ok worker-08     -               4.2k  $0.04  -",
      "|- ok worker-02     -               3.0k  $0.03  -",
      "|- ok worker-04     -               2.4k  $0.02  -",
      "|- ok worker-10     -               1.5k  $0.01  -",
      "|- ok worker-01     -               1.2k  $0.01  -",
      "|- ok worker-05     -                900  $0.01  -",
      "|- ok worker-09     -                800  $0.01  -",
      "... 3 more agents   -               1.3k  $0.01  -",
      "Use /context all to show every agent.",
      "",
      "Total: 141k tokens - $1.31 across 13 agents",
      "",
      "Tokens",
      "Input: 131,300",
      "Output: 9,000",
      "Cache Write: 1,000",
      "Total: 141,300",
      "",
      "Cost",
      "Total: $1.3130",
      "",
      "Context",
      "Current: 100,000 / 200,000 (50%)"
    ]
  );
}

#[test]
fn context_tree_all_renders_every_row() {
  let tree = json(
    r#"{
                "id": "root", "label": "fleet lead", "status": "active",
                "model": {"provider": "local-inference", "id": "z-ai/glm-5.3"},
                "ownUsage": {"input": 90000, "output": 9000, "cacheRead": 0,
                             "cacheWrite": 1000, "cost": {"total": 0.9}},
                "totalUsage": {"input": 131300, "output": 9000, "cacheRead": 0,
                               "cacheWrite": 1000, "cost": {"total": 1.313}},
                "contextUsage": {"tokens": 100000, "contextWindow": 200000,
                                 "percent": 50.0},
                "children": [
                    {"id": "worker-01", "label": "worker-01", "status": "done",
                     "ownUsage": {"input": 1200, "output": 0, "cacheRead": 0,
                                  "cacheWrite": 0, "cost": {"total": 0.012}},
                     "totalUsage": {"input": 1200, "output": 0, "cacheRead": 0,
                                   "cacheWrite": 0, "cost": {"total": 0.012}},
                     "children": []},
                    {"id": "worker-02", "label": "worker-02", "status": "done",
                     "ownUsage": {"input": 3000, "output": 0, "cacheRead": 0,
                                  "cacheWrite": 0, "cost": {"total": 0.03}},
                     "totalUsage": {"input": 3000, "output": 0, "cacheRead": 0,
                                   "cacheWrite": 0, "cost": {"total": 0.03}},
                     "children": []},
                    {"id": "worker-03", "label": "worker-03", "status": "done",
                     "ownUsage": {"input": 500, "output": 0, "cacheRead": 0,
                                  "cacheWrite": 0, "cost": {"total": 0.005}},
                     "totalUsage": {"input": 500, "output": 0, "cacheRead": 0,
                                   "cacheWrite": 0, "cost": {"total": 0.005}},
                     "children": []},
                    {"id": "worker-04", "label": "worker-04", "status": "done",
                     "ownUsage": {"input": 2400, "output": 0, "cacheRead": 0,
                                  "cacheWrite": 0, "cost": {"total": 0.024}},
                     "totalUsage": {"input": 2400, "output": 0, "cacheRead": 0,
                                   "cacheWrite": 0, "cost": {"total": 0.024}},
                     "children": []},
                    {"id": "worker-05", "label": "worker-05", "status": "done",
                     "ownUsage": {"input": 900, "output": 0, "cacheRead": 0,
                                  "cacheWrite": 0, "cost": {"total": 0.009}},
                     "totalUsage": {"input": 900, "output": 0, "cacheRead": 0,
                                   "cacheWrite": 0, "cost": {"total": 0.009}},
                     "children": []},
                    {"id": "worker-06", "label": "worker-06", "status": "running",
                     "ownUsage": {"input": 6000, "output": 0, "cacheRead": 0,
                                  "cacheWrite": 0, "cost": {"total": 0.06}},
                     "totalUsage": {"input": 6000, "output": 0, "cacheRead": 0,
                                   "cacheWrite": 0, "cost": {"total": 0.06}},
                     "children": []},
                    {"id": "worker-07", "label": "worker-07", "status": "done",
                     "ownUsage": {"input": 100, "output": 0, "cacheRead": 0,
                                  "cacheWrite": 0, "cost": {"total": 0.001}},
                     "totalUsage": {"input": 100, "output": 0, "cacheRead": 0,
                                   "cacheWrite": 0, "cost": {"total": 0.001}},
                     "children": []},
                    {"id": "worker-08", "label": "worker-08", "status": "done",
                     "ownUsage": {"input": 4200, "output": 0, "cacheRead": 0,
                                  "cacheWrite": 0, "cost": {"total": 0.042}},
                     "totalUsage": {"input": 4200, "output": 0, "cacheRead": 0,
                                   "cacheWrite": 0, "cost": {"total": 0.042}},
                     "children": []},
                    {"id": "worker-09", "label": "worker-09", "status": "done",
                     "ownUsage": {"input": 800, "output": 0, "cacheRead": 0,
                                  "cacheWrite": 0, "cost": {"total": 0.008}},
                     "totalUsage": {"input": 800, "output": 0, "cacheRead": 0,
                                   "cacheWrite": 0, "cost": {"total": 0.008}},
                     "children": []},
                    {"id": "worker-10", "label": "worker-10", "status": "done",
                     "ownUsage": {"input": 1500, "output": 0, "cacheRead": 0,
                                  "cacheWrite": 0, "cost": {"total": 0.015}},
                     "totalUsage": {"input": 1500, "output": 0, "cacheRead": 0,
                                   "cacheWrite": 0, "cost": {"total": 0.015}},
                     "children": []},
                    {"id": "worker-11", "label": "worker-11", "status": "done",
                     "ownUsage": {"input": 700, "output": 0, "cacheRead": 0,
                                  "cacheWrite": 0, "cost": {"total": 0.007}},
                     "totalUsage": {"input": 700, "output": 0, "cacheRead": 0,
                                   "cacheWrite": 0, "cost": {"total": 0.007}},
                     "children": []},
                    {"id": "worker-12", "label": "worker-12", "status": "done",
                     "model": {"provider": "local-inference", "id": "glm-5.3-fast"},
                     "ownUsage": {"input": 20000, "output": 0, "cacheRead": 0,
                                  "cacheWrite": 0, "cost": {"total": 0.2}},
                     "totalUsage": {"input": 20000, "output": 0, "cacheRead": 0,
                                   "cacheWrite": 0, "cost": {"total": 0.2}},
                     "children": []}
                ]
            }"#,
  );
  assert_eq!(
    plain(&context_tree_rows(&tree, 120, ContextTreeScope::EveryAgent)),
    vec![
      "Context",
      "",
      "Model: local-inference/z-ai/glm-5.3",
      "",
      "  agent             model         tokens   cost  context",
      "* fleet lead        glm-5.3         100k  $0.90  #####..... 50% (100k/200k)",
      "|- ok worker-01     -               1.2k  $0.01  -",
      "|- ok worker-02     -               3.0k  $0.03  -",
      "|- ok worker-03     -                500  $0.01  -",
      "|- ok worker-04     -               2.4k  $0.02  -",
      "|- ok worker-05     -                900  $0.01  -",
      "|- > worker-06      -               6.0k  $0.06  -",
      "|- ok worker-07     -                100  $0.00  -",
      "|- ok worker-08     -               4.2k  $0.04  -",
      "|- ok worker-09     -                800  $0.01  -",
      "|- ok worker-10     -               1.5k  $0.01  -",
      "|- ok worker-11     -                700  $0.01  -",
      "`- ok worker-12     glm-5.3-fast     20k  $0.20  -",
      "",
      "Total: 141k tokens - $1.31 across 13 agents",
      "",
      "Tokens",
      "Input: 131,300",
      "Output: 9,000",
      "Cache Write: 1,000",
      "Total: 141,300",
      "",
      "Cost",
      "Total: $1.3130",
      "",
      "Context",
      "Current: 100,000 / 200,000 (50%)"
    ]
  );
}

#[test]
fn context_tree_collapse_can_fold_the_root_into_the_summary() {
  let tree = json(
    r#"{
                "id": "root", "label": "orchestrator", "status": "active",
                "ownUsage": {"input": 50, "output": 0, "cacheRead": 0,
                             "cacheWrite": 0, "cost": {"total": 0.0}},
                "totalUsage": {"input": 15550, "output": 0, "cacheRead": 0,
                               "cacheWrite": 0, "cost": {"total": 0.0}},
                "contextUsage": {"tokens": 5000, "contextWindow": 200000,
                                 "percent": 2.5},
                "children": [
                    {"id": "scout-01", "label": "scout-01", "status": "done",
                     "ownUsage": {"input": 2000, "output": 0, "cacheRead": 0,
                                  "cacheWrite": 0, "cost": {"total": 0.0}},
                     "totalUsage": {"input": 2000, "output": 0, "cacheRead": 0,
                                   "cacheWrite": 0, "cost": {"total": 0.0}},
                     "children": []},
                    {"id": "scout-02", "label": "scout-02", "status": "done",
                     "ownUsage": {"input": 1900, "output": 0, "cacheRead": 0,
                                  "cacheWrite": 0, "cost": {"total": 0.0}},
                     "totalUsage": {"input": 1900, "output": 0, "cacheRead": 0,
                                   "cacheWrite": 0, "cost": {"total": 0.0}},
                     "children": []},
                    {"id": "scout-03", "label": "scout-03", "status": "done",
                     "ownUsage": {"input": 1800, "output": 0, "cacheRead": 0,
                                  "cacheWrite": 0, "cost": {"total": 0.0}},
                     "totalUsage": {"input": 1800, "output": 0, "cacheRead": 0,
                                   "cacheWrite": 0, "cost": {"total": 0.0}},
                     "children": []},
                    {"id": "scout-04", "label": "scout-04", "status": "done",
                     "ownUsage": {"input": 1700, "output": 0, "cacheRead": 0,
                                  "cacheWrite": 0, "cost": {"total": 0.0}},
                     "totalUsage": {"input": 1700, "output": 0, "cacheRead": 0,
                                   "cacheWrite": 0, "cost": {"total": 0.0}},
                     "children": []},
                    {"id": "scout-05", "label": "scout-05", "status": "done",
                     "ownUsage": {"input": 1600, "output": 0, "cacheRead": 0,
                                  "cacheWrite": 0, "cost": {"total": 0.0}},
                     "totalUsage": {"input": 1600, "output": 0, "cacheRead": 0,
                                   "cacheWrite": 0, "cost": {"total": 0.0}},
                     "children": []},
                    {"id": "scout-06", "label": "scout-06", "status": "done",
                     "ownUsage": {"input": 1500, "output": 0, "cacheRead": 0,
                                  "cacheWrite": 0, "cost": {"total": 0.0}},
                     "totalUsage": {"input": 1500, "output": 0, "cacheRead": 0,
                                   "cacheWrite": 0, "cost": {"total": 0.0}},
                     "children": []},
                    {"id": "scout-07", "label": "scout-07", "status": "done",
                     "ownUsage": {"input": 1400, "output": 0, "cacheRead": 0,
                                  "cacheWrite": 0, "cost": {"total": 0.0}},
                     "totalUsage": {"input": 1400, "output": 0, "cacheRead": 0,
                                   "cacheWrite": 0, "cost": {"total": 0.0}},
                     "children": []},
                    {"id": "scout-08", "label": "scout-08", "status": "done",
                     "ownUsage": {"input": 1300, "output": 0, "cacheRead": 0,
                                  "cacheWrite": 0, "cost": {"total": 0.0}},
                     "totalUsage": {"input": 1300, "output": 0, "cacheRead": 0,
                                   "cacheWrite": 0, "cost": {"total": 0.0}},
                     "children": []},
                    {"id": "scout-09", "label": "scout-09", "status": "done",
                     "ownUsage": {"input": 1200, "output": 0, "cacheRead": 0,
                                  "cacheWrite": 0, "cost": {"total": 0.0}},
                     "totalUsage": {"input": 1200, "output": 0, "cacheRead": 0,
                                   "cacheWrite": 0, "cost": {"total": 0.0}},
                     "children": []},
                    {"id": "scout-10", "label": "scout-10", "status": "done",
                     "ownUsage": {"input": 1100, "output": 0, "cacheRead": 0,
                                  "cacheWrite": 0, "cost": {"total": 0.0}},
                     "totalUsage": {"input": 1100, "output": 0, "cacheRead": 0,
                                   "cacheWrite": 0, "cost": {"total": 0.0}},
                     "children": []}
                ]
            }"#,
  );
  assert_eq!(
    plain(&context_tree_rows(&tree, 120, ContextTreeScope::Collapsed)),
    vec![
      "Context",
      "",
      "  agent             tokens   cost  context",
      "|- ok scout-01        2.0k  $0.00  -",
      "|- ok scout-02        1.9k  $0.00  -",
      "|- ok scout-03        1.8k  $0.00  -",
      "|- ok scout-04        1.7k  $0.00  -",
      "|- ok scout-05        1.6k  $0.00  -",
      "|- ok scout-06        1.5k  $0.00  -",
      "|- ok scout-07        1.4k  $0.00  -",
      "|- ok scout-08        1.3k  $0.00  -",
      "|- ok scout-09        1.2k  $0.00  -",
      "`- ok scout-10        1.1k  $0.00  -",
      "... 1 more agent        50  $0.00  -",
      "Use /context all to show every agent.",
      "",
      "Total: 16k tokens - $0.00 across 11 agents",
      "",
      "Tokens",
      "Input: 15,550",
      "Output: 0",
      "Total: 15,550",
      "",
      "Context",
      "Current: 5,000 / 200,000 (2.5%)"
    ]
  );
}

#[test]
fn js_to_fixed_matches_the_js_rounding() {
  assert_eq!(js_to_fixed(0.25, 1), "0.3");
  assert_eq!(js_to_fixed(0.5, 1), "0.5");
  assert_eq!(js_to_fixed(1.005, 2), "1.00");
  assert_eq!(js_to_fixed(2.675, 2), "2.67");
  assert_eq!(js_to_fixed(1.2345, 4), "1.2345");
  assert_eq!(js_to_fixed(1.0, 2), "1.00");
}

#[test]
fn grouped_matches_to_locale_string() {
  assert_eq!(grouped(0), "0");
  assert_eq!(grouped(999), "999");
  assert_eq!(grouped(1234), "1,234");
  assert_eq!(grouped(12_345_678), "12,345,678");
}

#[test]
fn truncate_plain_matches_truncate_to_width() {
  assert_eq!(truncate_plain("short", 10), "short");
  assert_eq!(truncate_plain("truncate me", 8), "trunc...");
  assert_eq!(truncate_plain("abcdef", 2), "..");
  assert_eq!(truncate_plain("abcdef", 1), ".");
}
