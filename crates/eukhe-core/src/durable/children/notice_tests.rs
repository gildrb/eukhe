use super::*;

#[test]
fn no_reply_notice_matches_the_ts_shape() {
  let report = ChildReport::CompletedWithoutReply {
    session_name: "f20-worker".to_owned(),
    last_assistant_text_preview: Some("done with the task".to_owned()),
    handback: None,
    acceptance: None,
  };
  assert_eq!(
            report.text(),
            "[child-exited: no-reply child:f20-worker]\n\nResume your work using the result below.\n\nLast assistant text: done with the task"
        );
}

#[test]
fn cancelled_notice_without_reason_has_no_body() {
  let report = ChildReport::Cancelled {
    session_name: "worker [x]".to_owned(),
    reason: None,
    handback: None,
  };
  assert_eq!(report.text(), "[child-exited: cancelled child:worker x]");
}

#[test]
fn cancelled_notice_carries_the_reason_body() {
  let report = ChildReport::Cancelled {
    session_name: "worker".to_owned(),
    reason: Some(DELETED_BY_PARENT.to_owned()),
    handback: None,
  };
  assert_eq!(
    report.text(),
    "[child-exited: cancelled child:worker]\n\nDeleted by parent orchestrator"
  );
}

#[test]
fn failure_notice_names_the_typed_failure() {
  let report = ChildReport::Failed {
    session_name: "lane".to_owned(),
    failure: Some(ChildFailure::Provider {
      kind: eukhe_types::pi_ai::StreamFailureKind::RateLimit,
    }),
    error: "429 usage limit".to_owned(),
    handback: None,
    acceptance: None,
  };
  assert_eq!(
            report.text(),
            "[child-failed: provider-rate_limit child:lane]\n\nResume your work using the result below.\n\n429 usage limit"
        );
  assert_eq!(
    report.origin(),
    InputOrigin::Report {
      report: Report::ChildFailed {
        child: "lane".to_owned(),
        failure: Some(ChildFailure::Provider {
          kind: eukhe_types::pi_ai::StreamFailureKind::RateLimit,
        }),
      },
    }
  );
}

#[test]
fn untyped_failure_checkpoint_keeps_the_ts_shape() {
  let report: ChildReport = serde_json::from_value(serde_json::json!({
      "kind": "failed", "sessionName": "lane", "error": "boom",
  }))
  .expect("a checkpoint from before typed failures loads");
  assert_eq!(
    report.text(),
    "[child-failed child:lane]\n\nResume your work using the result below.\n\nboom"
  );
}

#[test]
fn labels_collapse_whitespace_and_cap() {
  assert_eq!(rlm_child_label("  do\n the   thing "), "do the thing");
  assert_eq!(rlm_child_label(" \n"), "child agent");
  let long = "x".repeat(300);
  let label = rlm_child_label(&long);
  assert_eq!(label.chars().count(), LABEL_MAX_CHARS);
  assert!(label.ends_with(ELLIPSIS));
}
