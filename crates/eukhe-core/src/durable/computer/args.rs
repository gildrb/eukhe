use eukhe_desktop::{FindQuery, Step, TreeOptions, WindowFilter, WindowId, WindowSelector};
use serde::Deserialize;

use crate::settings::types::Consequence;

/// A call's arguments that do not parse.
#[derive(Debug, thiserror::Error)]
pub(super) enum ArgError {
  #[error("invalid arguments: {0}")]
  Json(#[from] serde_json::Error),
  #[error("invalid arguments: `window` takes `id`, or `app` and `title`, not both")]
  IdWithFilter,
}

/// `window`: an id from `computer_windows`, or a filter that must match
/// exactly one window.
#[derive(Debug, Deserialize)]
struct WindowArg {
  #[serde(default)]
  id: Option<WindowId>,
  #[serde(default)]
  app: Option<String>,
  #[serde(default)]
  title: Option<String>,
}

impl TryFrom<WindowArg> for WindowSelector {
  type Error = ArgError;

  fn try_from(arg: WindowArg) -> Result<Self, ArgError> {
    match arg {
      WindowArg {
        id: Some(id),
        app: None,
        title: None,
      } => Ok(Self::Id(id)),
      WindowArg {
        id: Some(_),
        app: Some(_),
        ..
      }
      | WindowArg {
        id: Some(_),
        title: Some(_),
        ..
      } => Err(ArgError::IdWithFilter),
      WindowArg {
        id: None,
        app,
        title,
      } => Ok(Self::Filter(WindowFilter { app, title })),
    }
  }
}

const fn yes() -> bool {
  true
}

#[derive(Debug, Deserialize)]
struct ObserveArgs {
  window: WindowArg,
  #[serde(default = "yes")]
  screenshot: bool,
  #[serde(default = "yes")]
  tree: bool,
  #[serde(default)]
  max_depth: Option<u32>,
  #[serde(default)]
  find: Option<FindQuery>,
}

/// Whether an observation takes a screenshot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Shot {
  Take,
  Skip,
}

/// What an observation reads of the window's elements.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum View {
  Tree(TreeOptions),
  /// Only the matching elements, instead of the tree.
  Find(FindQuery),
  Nothing,
}

/// One `computer_observe` call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Observe {
  pub(super) window: WindowSelector,
  pub(super) shot: Shot,
  pub(super) view: View,
}

/// The tree an observation reads by default: every interesting element,
/// down to `max_depth`.
pub(super) fn tree(max_depth: Option<u32>) -> TreeOptions {
  TreeOptions {
    max_depth,
    ..TreeOptions::default()
  }
}

impl Observe {
  pub(super) fn parse(args: serde_json::Value) -> Result<Self, ArgError> {
    let ObserveArgs {
      window,
      screenshot,
      tree: read_tree,
      max_depth,
      find,
    } = serde_json::from_value(args)?;
    let view = match (find, read_tree) {
      (Some(query), _) => View::Find(query),
      (None, true) => View::Tree(tree(max_depth)),
      (None, false) => View::Nothing,
    };
    Ok(Self {
      window: window.try_into()?,
      shot: if screenshot { Shot::Take } else { Shot::Skip },
      view,
    })
  }
}

/// One step of an act, with the consequential action it names, if any.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub(super) struct ActStep {
  #[serde(default)]
  pub(super) consequence: Option<Consequence>,
  #[serde(flatten)]
  pub(super) step: Step,
}

#[derive(Debug, Deserialize)]
struct ActArgs {
  window: WindowArg,
  steps: Vec<ActStep>,
  #[serde(default = "yes")]
  observe_after: bool,
}

/// Whether an act observes its window after its steps.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum After {
  Observe,
  Skip,
}

/// One `computer_act` call.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Act {
  pub(super) window: WindowSelector,
  pub(super) steps: Vec<ActStep>,
  pub(super) after: After,
}

impl Act {
  pub(super) fn parse(args: serde_json::Value) -> Result<Self, ArgError> {
    let ActArgs {
      window,
      steps,
      observe_after,
    } = serde_json::from_value(args)?;
    Ok(Self {
      window: window.try_into()?,
      steps,
      after: if observe_after {
        After::Observe
      } else {
        After::Skip
      },
    })
  }
}

#[cfg(test)]
#[path = "args_tests.rs"]
mod tests;
