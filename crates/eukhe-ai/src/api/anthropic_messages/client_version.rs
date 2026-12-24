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
  match required_version(error) {
    Some(required) if semver(required) > semver(sent) => Refusal::Retry {
      required: required.to_owned(),
    },
    required => Refusal::Final {
      required: required.map(str::to_owned),
    },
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
mod tests {
  use super::*;

  const REFUSAL: &str = r#"400 {"type":"error","error":{"type":"invalid_request_error","message":"Claude Code 2.1.280 does not support this model; version 2.1.300 or newer is required.","details":{"error_code":"claude_code_version_too_old"}}}"#;

  #[test]
  fn a_refusal_naming_a_newer_version_retries_with_it() {
    assert_eq!(
      refusal(REFUSAL, "2.1.280"),
      Refusal::Retry {
        required: "2.1.300".to_owned()
      }
    );
  }

  #[test]
  fn a_refusal_of_the_named_version_or_without_one_is_final() {
    assert_eq!(
      refusal(REFUSAL, "2.1.300"),
      Refusal::Final {
        required: Some("2.1.300".to_owned())
      }
    );
    assert_eq!(
      refusal(
        r#"400 {"details":{"error_code":"claude_code_version_too_old"}}"#,
        "2.1.321"
      ),
      Refusal::Final { required: None }
    );
  }

  #[test]
  fn other_errors_are_not_refusals() {
    assert_eq!(
      refusal(r#"400 {"error":{"message":"stop"}}"#, "2.1.321"),
      Refusal::Other
    );
  }

  #[test]
  fn versions_compare_by_number() {
    assert!(semver("2.1.1000") > semver("2.1.321"));
    assert_eq!(semver("2.1"), None);
    assert_eq!(semver("v2.1.3"), None);
  }

  #[test]
  fn a_learned_version_only_moves_forward_and_clones_share_it() {
    let version = ClientVersion::default();
    let shared = version.clone();
    version.learn("9.0.0");
    shared.learn("3.0.0");
    assert_eq!(shared.current(), "9.0.0");
  }
}
