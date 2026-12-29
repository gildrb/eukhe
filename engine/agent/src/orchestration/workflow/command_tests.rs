use super::*;

#[test]
fn parses_the_size_flag_and_the_request() {
  assert_eq!(
    parse_dynamic_workflow_args("--size large  review the repo"),
    Ok(DynamicWorkflowArgs {
      size: Some(WorkflowSize::Large),
      request: "review the repo".to_owned()
    })
  );
  assert_eq!(
    parse_dynamic_workflow_args("--size=small fix it"),
    Ok(DynamicWorkflowArgs {
      size: Some(WorkflowSize::Small),
      request: "fix it".to_owned()
    })
  );
  assert_eq!(
    parse_dynamic_workflow_args("review --size large"),
    Ok(DynamicWorkflowArgs {
      size: None,
      request: "review --size large".to_owned()
    })
  );
}

#[test]
fn rejects_an_unknown_size_and_an_empty_request() {
  let usage = "Usage: /dynamic-workflow [--size small|medium|large] <request>";
  let text = |args| parse_dynamic_workflow_args(args).map_err(|error| error.to_string());
  assert_eq!(
    [
      text("--size huge do it"),
      text("--size medium"),
      text("   ")
    ],
    [
      Err("Unknown workflow size: huge (small, medium, or large)".to_owned()),
      Err(usage.to_owned()),
      Err(usage.to_owned()),
    ]
  );
}
