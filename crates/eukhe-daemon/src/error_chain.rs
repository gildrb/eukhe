use std::fmt;

/// Display of `error` followed by every source of it, `": "`-joined.
pub(crate) struct ErrorChain<'a>(pub(crate) &'a (dyn std::error::Error + 'static));

impl fmt::Display for ErrorChain<'_> {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    write!(f, "{}", self.0)?;
    let mut source = self.0.source();
    while let Some(cause) = source {
      write!(f, ": {cause}")?;
      source = cause.source();
    }
    Ok(())
  }
}

#[cfg(test)]
#[path = "error_chain_tests.rs"]
mod tests;
