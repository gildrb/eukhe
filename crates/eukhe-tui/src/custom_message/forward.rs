use crate::theme::ThemeColor;
use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ForwardKind {
  Task,
  Context,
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Forward {
  pub kind: ForwardKind,
  pub user_messages: Vec<String>,
  pub images: usize,
  pub note: Option<String>,
  pub worker: Option<String>,
}

impl Forward {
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

  #[must_use]
  pub fn body(&self) -> String {
    let mut parts = self.user_messages.clone();
    if self.images > 0 {
      parts.push(format!(
        "[{} image{}]",
        self.images,
        if self.images == 1 { "" } else { "s" }
      ));
    }
    if let Some(note) = &self.note {
      parts.push(format!("[note from main] {note}"));
    }
    parts.join("\n\n")
  }
}

#[cfg(test)]
mod tests {
  use super::{Forward, ForwardKind};
  use serde_json::json;

  #[test]
  fn a_forward_keeps_the_users_words_in_order_and_labels_the_note() {
    let forward = Forward::from_details(&json!({
        "deliveryKind": "context",
        "userMessages": ["use  tabs\n", "and the v2 api"],
        "images": 1,
        "note": "the user asked this mid-run",
        "worker": "worker",
    }))
    .unwrap();
    assert_eq!(
      forward,
      Forward {
        kind: ForwardKind::Context,
        user_messages: vec!["use  tabs\n".to_string(), "and the v2 api".to_string()],
        images: 1,
        note: Some("the user asked this mid-run".to_string()),
        worker: Some("worker".to_string()),
      }
    );
    assert_eq!(
      forward.body(),
      "use  tabs\n\n\nand the v2 api\n\n[1 image]\n\n[note from main] the user asked this mid-run"
    );
    assert_eq!(
      Forward::from_details(&json!({"deliveryKind": "steer"})),
      None
    );
  }
}
