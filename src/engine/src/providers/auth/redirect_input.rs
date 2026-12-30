use std::fmt;

use eukhe_bend::rules::redirect_input as rules;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PastedAuthorization {
  pub code: String,
  pub state: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifiedAuthorization {
  pub code: String,
  pub state: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RedirectInputError {
  MissingCode,
  StateMismatch,
  Provider {
    error: String,
    description: Option<String>,
  },
}

impl From<rules::Fail> for RedirectInputError {
  fn from(fail: rules::Fail) -> Self {
    match fail {
      rules::Fail::MissingCode => RedirectInputError::MissingCode,
      rules::Fail::StateMismatch => RedirectInputError::StateMismatch,
      rules::Fail::Provider { error, description } => {
        RedirectInputError::Provider { error, description }
      }
    }
  }
}

impl fmt::Display for RedirectInputError {
  fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
    formatter.write_str(&rules::text(&match self {
      RedirectInputError::MissingCode => rules::Fail::MissingCode,
      RedirectInputError::StateMismatch => rules::Fail::StateMismatch,
      RedirectInputError::Provider { error, description } => rules::Fail::Provider {
        error: error.clone(),
        description: description.clone(),
      },
    }))
  }
}

impl std::error::Error for RedirectInputError {}

impl PastedAuthorization {
  /// # Errors
  pub fn verify_state(
    self,
    expected_state: &str,
  ) -> Result<VerifiedAuthorization, RedirectInputError> {
    let (code, state) = rules::verify(&self.code, self.state.as_deref(), expected_state)?;
    Ok(VerifiedAuthorization { code, state })
  }
}

#[must_use]
pub fn clean_paste(input: &str) -> String {
  rules::clean(input)
}

/// # Errors
pub fn parse_redirect_input(input: &str) -> Result<PastedAuthorization, RedirectInputError> {
  let pasted = rules::parse(input)?;
  Ok(PastedAuthorization {
    code: pasted.code,
    state: pasted.state,
  })
}

#[must_use]
pub fn exchange_retry_notice(error: &str) -> String {
  rules::notice(error)
}

#[cfg(test)]
#[path = "redirect_input_tests.rs"]
mod tests;
