use super::*;

#[test]
fn failure_notice_names_the_typed_failure() {
  let report = ChildReport::Failed {
    session_name: "lane [x]".to_owned(),
    failure: Some(ChildFailure::Provider {
      kind: eukhe_types::pi_ai::StreamFailureKind::RateLimit,
    }),
    error: "429 usage limit".to_owned(),
    handback: None,
    acceptance: None,
  };
  let text = report.text();
  assert!(text.starts_with("[child-failed: provider-rate_limit child:lane x]"));
  assert!(text.ends_with("429 usage limit"));
  assert_eq!(
    report.origin(),
    InputOrigin::Report {
      report: Report::ChildFailed {
        child: "lane x".to_owned(),
        failure: Some(ChildFailure::Provider {
          kind: eukhe_types::pi_ai::StreamFailureKind::RateLimit,
        }),
      },
    }
  );
}

#[test]
fn an_untyped_failure_checkpoint_preserves_the_error_without_inventing_a_kind() {
  let report: ChildReport = serde_json::from_value(serde_json::json!({
      "kind": "failed", "sessionName": "lane", "error": "boom",
  }))
  .expect("a checkpoint from before typed failures loads");
  assert!(matches!(
    report.origin(),
    InputOrigin::Report {
      report: Report::ChildFailed { failure: None, .. }
    }
  ));
  assert!(report.text().ends_with("boom"));
}

#[test]
fn labels_collapse_whitespace_and_cap() {
  assert_eq!(rlm_child_label("  do\n the   thing "), "do the thing");
  assert_ne!(rlm_child_label(" \n").trim(), "");
  let long = "x".repeat(300);
  let label = rlm_child_label(&long);
  assert_eq!(label.chars().count(), LABEL_MAX_CHARS);
  assert!(label.ends_with(ELLIPSIS));
}
