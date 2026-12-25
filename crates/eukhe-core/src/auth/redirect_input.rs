use std::fmt;

use eukhe_bend::rules::redirect_input as rules;

/// One parsed paste: the authorization code and the echoed `state`
/// (`None` when the paste carries none, e.g. a bare code).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PastedAuthorization {
  pub code: String,
  pub state: Option<String>,
}

/// A code whose echoed state matched the login's own (a paste without
/// a state takes the login's state).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifiedAuthorization {
  pub code: String,
  pub state: String,
}

/// Why a paste (or a browser redirect) cannot complete the login. Every
/// variant is retryable: the user pastes again or signs in again.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RedirectInputError {
  /// The input carries no authorization code.
  MissingCode,
  /// The echoed state is not this login's.
  StateMismatch,
  /// The authorization server answered an OAuth error (`error=`).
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
  /// Check the echoed state against the login's own.
  ///
  /// # Errors
  ///
  /// Returns [`RedirectInputError::StateMismatch`] when the paste echoes
  /// another login's state.
  pub fn verify_state(
    self,
    expected_state: &str,
  ) -> Result<VerifiedAuthorization, RedirectInputError> {
    let (code, state) = rules::verify(&self.code, self.state.as_deref(), expected_state)?;
    Ok(VerifiedAuthorization { code, state })
  }
}

/// One pasted token as typed: whitespace anywhere (a wrapped terminal
/// line breaks it, a copy adds a trailing newline) and invisible
/// zero-width characters dropped, then wrapping quotes, backticks, or
/// angle brackets trimmed. Codes, addresses, and API keys never contain
/// either.
#[must_use]
pub fn clean_paste(input: &str) -> String {
  rules::clean(input)
}

/// Parse one pasted authorization input: a callback address (any host,
/// port, or path; with or without a scheme, a trailing slash, a
/// fragment, or extra parameters; code and state in the query or the
/// fragment), a `code=..&state=..` query string, a `code#state` pair,
/// or a bare code, cleaned by [`clean_paste`] first; query values are
/// percent-decoded.
///
/// # Errors
///
/// Returns [`RedirectInputError::MissingCode`] when no code is present
/// and [`RedirectInputError::Provider`] when the redirect carries an
/// OAuth `error`.
pub fn parse_redirect_input(input: &str) -> Result<PastedAuthorization, RedirectInputError> {
  let pasted = rules::parse(input)?;
  Ok(PastedAuthorization {
    code: pasted.code,
    state: pasted.state,
  })
}

/// The notice of a failed token exchange: the real reason, then the two
/// ways forward (the same login stays open with its verifier and state).
#[must_use]
pub fn exchange_retry_notice(error: &str) -> String {
  rules::notice(error)
}

#[cfg(test)]
#[path = "redirect_input_tests.rs"]
mod tests;
