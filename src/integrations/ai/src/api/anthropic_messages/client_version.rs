use std::sync::{Arc, Mutex, PoisonError};

pub(crate) const PINNED: &str = "2.1.325";

#[derive(Debug, Clone)]
pub struct ClientVersion(Arc<Mutex<String>>);

impl Default for ClientVersion {
  fn default() -> Self {
    Self(Arc::new(Mutex::new(PINNED.to_owned())))
  }
}

impl ClientVersion {
  pub(crate) fn current(&self) -> String {
    self
      .0
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .clone()
  }

  pub(crate) fn learn(&self, required: &str) {
    let mut held = self.0.lock().unwrap_or_else(PoisonError::into_inner);
    if semver(required) > semver(&held) {
      required.clone_into(&mut *held);
    }
  }
}

const TOO_OLD_CODE: &str = "claude_code_version_too_old";

const REQUIRED_SUFFIX: &str = " or newer is required";

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Refusal {
  Other,
  Retry { required: String },
  Final { required: Option<String> },
}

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

pub(crate) fn refusal_message(sent: &str, required: Option<&str>, detail: &str) -> String {
  let requirement = required.map_or_else(String::new, |required| {
    format!(" (it requires {required} or newer)")
  });
  format!(
        "Anthropic refused the subscription request: client version {sent} is too old for this model{requirement}. Run `eukhe update`. Provider error: {detail}"
    )
}

fn required_version(error: &str) -> Option<&str> {
  let lower = error.to_ascii_lowercase();
  let end = lower.find(REQUIRED_SUFFIX)?;
  let start = error[..end].rfind(' ').map_or(0, |space| space + 1);
  let version = &error[start..end];
  semver(version).map(|_| version)
}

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
