use std::fmt;
use std::num::NonZeroU32;
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::error::WindowError;
use crate::geometry::GlobalRect;

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct WindowId(Arc<str>);

impl WindowId {
  #[must_use]
  pub fn new(id: &str) -> Self {
    Self(Arc::from(id))
  }

  #[must_use]
  pub fn as_str(&self) -> &str {
    &self.0
  }
}

impl fmt::Display for WindowId {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.write_str(&self.0)
  }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Pid(pub u32);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Focus {
  Focused,
  Unfocused,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Window {
  pub id: WindowId,
  pub title: String,
  pub app: String,
  pub pid: Option<Pid>,
  pub bounds: GlobalRect,
  pub focus: Focus,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WindowFilter {
  #[serde(default)]
  pub app: Option<String>,
  #[serde(default)]
  pub title: Option<String>,
}

impl WindowFilter {
  #[must_use]
  pub fn matches(&self, window: &Window) -> bool {
    contains_folded(&window.app, self.app.as_deref())
      && contains_folded(&window.title, self.title.as_deref())
  }
}

fn contains_folded(text: &str, needle: Option<&str>) -> bool {
  needle.is_none_or(|needle| text.to_lowercase().contains(&needle.to_lowercase()))
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WindowSelector {
  Id(WindowId),
  Filter(WindowFilter),
}

const LISTED_CANDIDATES: usize = 20;

impl WindowSelector {
  pub(crate) fn resolve(&self, windows: Vec<Window>) -> Result<Window, WindowError> {
    match self {
      Self::Id(id) => windows
        .into_iter()
        .find(|window| window.id == *id)
        .ok_or_else(|| WindowError::NotFound(id.clone())),
      Self::Filter(filter) => {
        let mut matches = windows.into_iter().filter(|window| filter.matches(window));
        match (matches.next(), matches.next()) {
          (Some(only), None) => Ok(only),
          (None, _) => Err(WindowError::NoMatch(filter.clone())),
          (Some(first), Some(second)) => Err(WindowError::Ambiguous {
            candidates: [first, second]
              .into_iter()
              .chain(matches)
              .take(LISTED_CANDIDATES)
              .map(WindowSummary::from)
              .collect(),
          }),
        }
      }
    }
  }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WindowSummary {
  pub id: WindowId,
  pub app: String,
  pub title: String,
}

impl From<Window> for WindowSummary {
  fn from(window: Window) -> Self {
    let Window { id, app, title, .. } = window;
    Self { id, app, title }
  }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Access {
  Granted,
  Denied,
  Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Support {
  Supported,
  Unsupported,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BackendKind {
  Macos,
  X11,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Lock {
  Unlocked,
  Locked,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DisplayPower {
  Awake,
  Asleep,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScreenState {
  pub lock: Lock,
  pub display: DisplayPower,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum SecureInput {
  Off,
  On { app: Option<String> },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Capabilities {
  pub backend: BackendKind,
  pub capture: Access,
  pub input: Access,
  pub accessibility: Access,
  pub background_input: Support,
  pub takeover: Support,
  pub menus: Support,
  pub applications: Support,
  pub escape_stop: Support,
  pub secure_input: SecureInput,
  pub screen: ScreenState,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Takeover {
  Refuse,
  Fallback,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DeliveryMode {
  Background,
  Takeover,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MenuPress {
  Allow,
  Refuse,
}

impl From<Takeover> for MenuPress {
  fn from(policy: Takeover) -> Self {
    match policy {
      Takeover::Refuse => Self::Refuse,
      Takeover::Fallback => Self::Allow,
    }
  }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImageCaps {
  pub max_width: NonZeroU32,
  pub max_height: NonZeroU32,
}

#[cfg(test)]
mod tests {
  use super::*;

  fn window(id: &str, app: &str, title: &str) -> Window {
    Window {
      id: WindowId::new(id),
      title: title.to_owned(),
      app: app.to_owned(),
      pid: Some(Pid(1)),
      bounds: GlobalRect {
        x: 0,
        y: 0,
        width: 100,
        height: 100,
      },
      focus: Focus::Unfocused,
    }
  }

  #[test]
  fn a_filter_names_one_window_or_lists_the_candidates() {
    let windows = || {
      vec![
        window("1", "TextEdit", "Notes.txt"),
        window("2", "TextEdit", "Todo.txt"),
        window("3", "Safari", "Start"),
      ]
    };
    let filter = |app: &str, title: Option<&str>| {
      WindowSelector::Filter(WindowFilter {
        app: Some(app.to_owned()),
        title: title.map(str::to_owned),
      })
    };
    assert_eq!(
      filter("safari", None).resolve(windows()),
      Ok(window("3", "Safari", "Start"))
    );
    assert_eq!(
      filter("textedit", Some("TODO")).resolve(windows()),
      Ok(window("2", "TextEdit", "Todo.txt"))
    );
    assert_eq!(
      filter("textedit", None).resolve(windows()),
      Err(WindowError::Ambiguous {
        candidates: vec![
          WindowSummary::from(window("1", "TextEdit", "Notes.txt")),
          WindowSummary::from(window("2", "TextEdit", "Todo.txt")),
        ]
      })
    );
    assert_eq!(
      WindowSelector::Id(WindowId::new("9")).resolve(windows()),
      Err(WindowError::NotFound(WindowId::new("9")))
    );
  }
}
