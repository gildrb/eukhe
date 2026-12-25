use std::sync::{Arc, Mutex, PoisonError};

/// The version sent first: the client's newest npm release, `2.1.325`.
pub(crate) const PINNED: &str = "2.1.325";

/// The client version one provider's subscription requests send: [`PINNED`],
/// or the newest version a refusal named. Clones share it; each provider
/// built with `anthropic_messages_api` owns one, so a session's later
/// requests send the version its first refused request learned.
#[derive(Debug, Clone)]
pub struct ClientVersion(Arc<Mutex<String>>);

impl Default for ClientVersion {
  fn default() -> Self {
    Self(Arc::new(Mutex::new(PINNED.to_owned())))
  }
}

impl ClientVersion {
  /// The version the next request sends.
  pub(crate) fn current(&self) -> String {
    self
      .0
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .clone()
  }

  /// Keeps `required` when it is newer than the version held (concurrent
  /// refusals never move it back).
  pub(crate) fn learn(&self, required: &str) {
    let mut held = self.0.lock().unwrap_or_else(PoisonError::into_inner);
    if semver(required) > semver(&held) {
      required.clone_into(&mut *held);
    }
  }
}

/// The error code of the refusal.
const TOO_OLD_CODE: &str = "claude_code_version_too_old";

/// The text that follows the required version in the refusal's message.
const REQUIRED_SUFFIX: &str = " or newer is required";

/// What a failed request's error says about the version it sent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Refusal {
  /// The failure is not a version refusal.
  Other,
  /// Refused, naming a version newer than the one sent: retry with it.
  Retry { required: String },
  /// Refused with no newer version to retry with: none named, or one the
  /// request already sent.
  Final { required: Option<String> },
}

/// The refusal in the failure text `error` of a request that sent `sent`.
pub(crate) fn refusal(error: &str, sent: &str) -> Refusal {
  if !error.contains(TOO_OLD_CODE) {
    return Refusal::Other;
  }
  let Some(required) = required_version(error) else {
    return Refusal::Final { required: None };
  };
  if semver(required) > semver(sent) {
    Refusal::Retry {
      required: required.to_owned(),
    }
  } else {
    Refusal::Final {
      required: Some(required.to_owned()),
    }
  }
}

/// The user-facing error of a final refusal: the cause, then the
/// provider's error `detail`.
pub(crate) fn refusal_message(sent: &str, required: Option<&str>, detail: &str) -> String {
  let requirement = required.map_or_else(String::new, |required| {
    format!(" (it requires {required} or newer)")
  });
  format!(
        "Anthropic refused the subscription request: client version {sent} is too old for this model{requirement}. Run `eukhe update`. Provider error: {detail}"
    )
}

/// The `X.Y.Z` before " or newer is required", when it is a version.
fn required_version(error: &str) -> Option<&str> {
  let lower = error.to_ascii_lowercase();
  let end = lower.find(REQUIRED_SUFFIX)?;
  let start = error[..end].rfind(' ').map_or(0, |space| space + 1);
  let version = &error[start..end];
  semver(version).map(|_| version)
}

/// `X.Y.Z` as numbers, compared part by part.
fn semver(version: &str) -> Option<(u64, u64, u64)> {
  let mut parts = version.split('.').map(str::parse::<u64>);
  let (Some(Ok(major)), Some(Ok(minor)), Some(Ok(patch)), None) =
    (parts.next(), parts.next(), parts.next(), parts.next())
  else {
    return None;
  };
  Some((major, minor, patch))
}

#[cfg(test)]
#[path = "client_version_tests.rs"]
mod tests;
