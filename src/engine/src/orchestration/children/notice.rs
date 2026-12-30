use eukhe_types::input_origin::{ChildExit, ChildFailure, InputOrigin, Report};

use super::host::RlmChildVerdict;
use super::registry::HandbackOutcome;
use super::work_list::Stopped;
use crate::orchestration::agent_messaging::sanitize_message_header_value;
use serde::{Deserialize, Serialize};

const LABEL_MAX_CHARS: usize = 200;
const ELLIPSIS: &str = "...";

pub(crate) const DELETED_BY_PARENT: &str = "Deleted by parent orchestrator";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
  tag = "kind",
  rename_all = "camelCase",
  rename_all_fields = "camelCase"
)]
pub(crate) enum ChildReport {
  Cancelled {
    session_name: String,
    reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    handback: Option<HandbackOutcome>,
  },
  CompletedWithoutReply {
    session_name: String,
    last_assistant_text_preview: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    handback: Option<HandbackOutcome>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    acceptance: Option<RlmChildVerdict>,
  },
  Stopped {
    session_name: String,
    stopped: Stopped,
    last_assistant_text_preview: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    handback: Option<HandbackOutcome>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    acceptance: Option<RlmChildVerdict>,
  },
  Failed {
    session_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    failure: Option<ChildFailure>,
    error: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    handback: Option<HandbackOutcome>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    acceptance: Option<RlmChildVerdict>,
  },
}

impl ChildReport {
  pub(crate) fn origin(&self) -> InputOrigin {
    InputOrigin::Report {
      report: self.report(),
    }
  }

  pub(crate) fn text(&self) -> String {
    let (mut body, preview, acceptance, handback) = match self {
      Self::Cancelled {
        reason, handback, ..
      } => (reason.clone().unwrap_or_default(), None, None, handback),
      Self::CompletedWithoutReply {
        last_assistant_text_preview,
        handback,
        acceptance,
        ..
      } => (
        String::new(),
        last_assistant_text_preview.as_deref(),
        acceptance.as_ref(),
        handback,
      ),
      Self::Stopped {
        stopped,
        last_assistant_text_preview,
        handback,
        acceptance,
        ..
      } => (
        stopped.text(),
        last_assistant_text_preview.as_deref(),
        acceptance.as_ref(),
        handback,
      ),
      Self::Failed {
        error,
        handback,
        acceptance,
        ..
      } => (error.clone(), None, acceptance.as_ref(), handback),
    };
    let sections = [
      preview
        .filter(|text| !text.is_empty())
        .map(|text| format!("Last assistant text: {text}")),
      acceptance.map(RlmChildVerdict::text),
      handback.as_ref().map(HandbackOutcome::text),
    ];
    for section in sections.into_iter().flatten() {
      if body.is_empty() {
        body = section;
      } else {
        body.push_str("\n\n");
        body.push_str(&section);
      }
    }
    self.report().render(&body)
  }

  fn report(&self) -> Report {
    match self {
      Self::Cancelled { session_name, .. } => Report::ChildExited {
        child: sanitize_message_header_value(session_name),
        exit: ChildExit::Cancelled,
      },
      Self::CompletedWithoutReply { session_name, .. } => Report::ChildExited {
        child: sanitize_message_header_value(session_name),
        exit: ChildExit::NoReply,
      },
      Self::Stopped {
        session_name,
        stopped,
        ..
      } => Report::ChildStopped {
        child: sanitize_message_header_value(session_name),
        left: stopped.left.len(),
        items: stopped.items,
      },
      Self::Failed {
        session_name,
        failure,
        ..
      } => Report::ChildFailed {
        child: sanitize_message_header_value(session_name),
        failure: *failure,
      },
    }
  }
}

pub(crate) fn rlm_child_label(prompt: &str) -> String {
  let collapsed = prompt.split_whitespace().collect::<Vec<_>>().join(" ");
  if collapsed.is_empty() {
    return "child agent".to_owned();
  }
  if collapsed.chars().count() <= LABEL_MAX_CHARS {
    return collapsed;
  }
  let kept: String = collapsed
    .chars()
    .take(LABEL_MAX_CHARS - ELLIPSIS.len())
    .collect();
  format!("{}{ELLIPSIS}", kept.trim_end())
}

#[cfg(test)]
#[path = "notice_tests.rs"]
mod tests;
