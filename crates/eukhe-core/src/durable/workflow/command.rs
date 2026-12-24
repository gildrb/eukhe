use eukhe_types::workflow::WorkflowSize;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum DynamicWorkflowArgsError {
  #[error("Usage: /dynamic-workflow [--size small|medium|large] <request>")]
  Usage,
  #[error("Unknown workflow size: {name} (small, medium, or large)")]
  UnknownSize { name: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DynamicWorkflowArgs {
  pub(crate) size: Option<WorkflowSize>,
  pub(crate) request: String,
}

/// # Errors
pub(crate) fn parse_dynamic_workflow_args(
  args: &str,
) -> Result<DynamicWorkflowArgs, DynamicWorkflowArgsError> {
  let rest = args.trim();
  let (size, request) = if let Some(after) = rest.strip_prefix("--size") {
    let after = after.strip_prefix('=').unwrap_or(after).trim_start();
    let end = after.find(char::is_whitespace).unwrap_or(after.len());
    let name = &after[..end];
    if name.is_empty() {
      return Err(DynamicWorkflowArgsError::Usage);
    }
    let size = WorkflowSize::parse(name).ok_or_else(|| DynamicWorkflowArgsError::UnknownSize {
      name: name.to_owned(),
    })?;
    (Some(size), after[end..].trim())
  } else {
    (None, rest)
  };
  if request.is_empty() {
    return Err(DynamicWorkflowArgsError::Usage);
  }
  Ok(DynamicWorkflowArgs {
    size,
    request: request.to_owned(),
  })
}

#[cfg(test)]
mod tests {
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
}
