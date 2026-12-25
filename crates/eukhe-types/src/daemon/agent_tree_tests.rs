use serde_json::json;

use super::*;

/// A spawn's runtime metadata reads as the node's place; the other
/// metadata keys stay out of it.
#[test]
fn spawn_metadata_reads_as_the_place() {
  let metadata = json!({
      "kind": "subagent",
      "rlmChildId": "sub-1",
      "treeRole": "left",
      "treeScope": ["crates/eukhe-tui", "docs"],
      "treePath": "L",
      "treeAllowance": 7,
  });
  assert_eq!(
    serde_json::from_value::<TreePlace>(metadata).expect("a place"),
    TreePlace {
      role: TreeRole::Left,
      scope: vec!["crates/eukhe-tui".to_string(), "docs".to_string()],
      path: "L".to_string(),
      deadline: None,
    }
  );
}

/// A check's status line names its state, elapsed time, command,
/// place and the last output it printed.
#[test]
fn check_progress_reads_as_a_status_line() {
  let progress = |phase| CheckProgress {
    child: "sub-1".to_string(),
    place: CheckPlace::Checkout,
    command: "./check.sh".to_string(),
    elapsed_ms: 750_400,
    phase,
  };
  assert_eq!(
            [
                progress(CheckPhase::Running {
                    last_line: Some("waiting for a slot".to_string()),
                })
                .text(),
                progress(CheckPhase::Ended {
                    outcome: CheckOutcome::Failed { code: Some(1) },
                    last_lines: vec!["FMT FAILED".to_string(), "CHECK EXIT 1".to_string()],
                })
                .text(),
                CheckProgress {
                    place: CheckPlace::Integration,
                    elapsed_ms: 3_723_000,
                    ..progress(CheckPhase::Ended {
                        outcome: CheckOutcome::Passed,
                        last_lines: vec!["ok".to_string()],
                    })
                }
                .text(),
            ],
            [
                "check running 12m 30s: ./check.sh (sub-1's checkout); last line: waiting for a slot",
                "check failed (exit 1) in 12m 30s: ./check.sh (sub-1's checkout); last lines: FMT FAILED | CHECK EXIT 1",
                "check passed in 1h 2m 3s: ./check.sh (after sub-1's integration)",
            ]
        );
}
