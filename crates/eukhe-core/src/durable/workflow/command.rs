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
    let Some(size) = WorkflowSize::parse(name) else {
      return Err(::core::convert::Into::into(
        DynamicWorkflowArgsError::UnknownSize {
          name: name.to_owned(),
        },
      ));
    };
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
#[path = "command_tests.rs"]
mod tests;
