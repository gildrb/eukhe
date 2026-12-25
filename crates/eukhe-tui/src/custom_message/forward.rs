use crate::theme::ThemeColor;
use serde_json::Value;

/// How the worker takes a forwarded message.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ForwardKind {
  /// New work.
  Task,
  /// Information for the running work: folded in, no change of course.
  Context,
  /// A change of course: the worker re-plans at its next boundary.
  Redirect,
}

impl ForwardKind {
  fn parse(kind: &str) -> Option<Self> {
    match kind {
      "task" => Some(Self::Task),
      "context" => Some(Self::Context),
      "redirect" => Some(Self::Redirect),
      _ => None,
    }
  }

  /// The row's label.
  #[must_use]
  pub fn label(self) -> &'static str {
    self.presentation().0
  }

  pub(super) fn presentation(self) -> (&'static str, ThemeColor) {
    match self {
      Self::Task => ("Task", ThemeColor::Accent),
      Self::Context => ("Context", ThemeColor::Accent),
      Self::Redirect => ("Redirect", ThemeColor::Warning),
    }
  }
}

/// One forward: its kind, the user's messages in order, main's note.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Forward {
  pub kind: ForwardKind,
  /// Each forwarded user message's text, verbatim, in order.
  pub user_messages: Vec<String>,
  /// How many images rode the messages (the rows name the count).
  pub images: usize,
  /// Main's own note, labelled apart from the user's words.
  pub note: Option<String>,
  /// The worker it went to (main's tool card names it).
  pub worker: Option<String>,
}

impl Forward {
  /// The forward a row's or a tool result's `details` carry
  /// (`deliveryKind`, `userMessages`: each message's text, `images`: the
  /// image count, `note`, `worker`); `None` when they carry none.
  #[must_use]
  pub fn from_details(details: &Value) -> Option<Self> {
    let kind = ForwardKind::parse(details.get("deliveryKind")?.as_str()?)?;
    let text = |key: &str| {
      details
        .get(key)
        .and_then(Value::as_str)
        .filter(|text| !text.trim().is_empty())
        .map(str::to_string)
    };
    Some(Self {
      kind,
      user_messages: details
        .get("userMessages")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_string)
        .collect(),
      images: details
        .get("images")
        .and_then(Value::as_u64)
        .and_then(|count| usize::try_from(count).ok())
        .unwrap_or_default(),
      note: text("note"),
      worker: text("worker"),
    })
  }

  /// The body every view shows: the user's messages (a blank line
  /// between two), the image count, then `[note from main] <note>`.
  #[must_use]
  pub fn body(&self) -> String {
    let mut parts = self.user_messages.clone();
    if self.images > 0 {
      parts.push(format!(
        "[{}]",
        crate::memory_block::plural(self.images as u64, "image", "images")
      ));
    }
    if let Some(note) = &self.note {
      parts.push(format!("[note from main] {note}"));
    }
    parts.join("\n\n")
  }
}

#[cfg(test)]
#[path = "forward_tests.rs"]
mod tests;
