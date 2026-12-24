use std::fmt::Write as _;

use serde::{Deserialize, Serialize};

pub const DEFAULT_MAX_LINES: u64 = 2000;
pub const DEFAULT_MAX_BYTES: u64 = 50 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OmittedOutput {
  pub bytes: u64,
  pub lines: u64,
  pub at: OmittedAt,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum OmittedAt {
  Start,
  End,
  AfterLine(u64),
}

#[must_use]
pub fn describe_bound(omitted: Option<&OmittedOutput>, artifact: Option<&str>) -> String {
  let mut text = String::new();
  if let Some(omitted) = omitted {
    let at = match omitted.at {
      OmittedAt::Start => "at the start".to_owned(),
      OmittedAt::End => "at the end".to_owned(),
      OmittedAt::AfterLine(kept) => format!("after line {kept}"),
    };
    let _infallible = write!(
      text,
      "{} bytes ({} lines) omitted {at}.",
      omitted.bytes, omitted.lines
    );
  }
  if let Some(artifact) = artifact {
    if !text.is_empty() {
      text.push(' ');
    }
    let _infallible = write!(text, "Full output: {artifact}");
  }
  text
}

#[must_use]
pub fn bound_notice(omitted: Option<&OmittedOutput>, artifact: Option<&str>) -> String {
  format!(
    "<harness>\n[info] Output bounded. {}\n</harness>",
    describe_bound(omitted, artifact)
  )
}
