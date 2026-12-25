mod readback;
mod registry;
mod role;
mod stale;
pub(crate) mod tree;

use std::fmt;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::str::FromStr;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::error::Error;
use crate::geometry::ElementBounds;
use crate::types::{Focus, Window};

pub(crate) use readback::{text_readback, FieldKind};
pub(crate) use registry::Registry;
pub use role::{Role, TextLines};
pub(crate) use stale::{find_read_as, follow_row, refind_in, WindowRead};
pub(crate) use tree::{query, snapshot, SnapshotLimits};
pub use tree::{FindQuery, FoundNode, Tree, TreeOptions, TreeScope, Truncation};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ElementRef(u64);

impl fmt::Display for ElementRef {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    write!(f, "e{}", self.0)
  }
}

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("{0:?} is not a ref; refs look like e12")]
pub struct RefSyntax(String);

impl FromStr for ElementRef {
  type Err = RefSyntax;

  fn from_str(text: &str) -> Result<Self, RefSyntax> {
    text
      .strip_prefix('e')
      .and_then(|digits| digits.parse().ok())
      .map(Self)
      .ok_or_else(|| RefSyntax(text.to_owned()))
  }
}

impl Serialize for ElementRef {
  fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
    serializer.collect_str(self)
  }
}

impl<'de> Deserialize<'de> for ElementRef {
  fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
    std::borrow::Cow::<'de, str>::deserialize(deserializer)?
      .parse()
      .map_err(serde::de::Error::custom)
  }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Identity(pub(crate) u64);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Fingerprint(u64);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Availability {
  Enabled,
  Disabled,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Selection {
  Selected,
  Unselected,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Completeness {
  Whole,
  Partial,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Unread {
  Count(u32),
  Unknown,
}

impl Unread {
  pub(crate) fn add(self, other: Self) -> Self {
    match (self, other) {
      (Self::Count(a), Self::Count(b)) => Self::Count(a.saturating_add(b)),
      (Self::Unknown, _) | (_, Self::Unknown) => Self::Unknown,
    }
  }

  pub(crate) fn any(self) -> bool {
    match self {
      Self::Count(count) => count > 0,
      Self::Unknown => true,
    }
  }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct AxProps {
  pub(crate) role: Role,
  pub(crate) native_role: String,
  pub(crate) title: Option<String>,
  pub(crate) value: Option<String>,
  pub(crate) description: Option<String>,
  pub(crate) role_name: Option<String>,
  pub(crate) availability: Availability,
  pub(crate) focus: Focus,
  pub(crate) selection: Selection,
  pub(crate) bounds: Option<ElementBounds>,
  pub(crate) actions: Vec<String>,
  pub(crate) child_count: u32,
  pub(crate) identity: Option<Identity>,
  pub(crate) fields: Completeness,
  pub(crate) label_read: Completeness,
  pub(crate) unread_children: Unread,
}

impl AxProps {
  pub(crate) fn label(&self) -> Option<&str> {
    [&self.title, &self.description, &self.role_name]
      .into_iter()
      .filter_map(|label| Some(label.as_deref()?.trim()))
      .find(|label| !label.is_empty())
  }

  pub(crate) fn fingerprint(&self) -> Fingerprint {
    fingerprint(&self.role, self.label())
  }

  fn named(&self) -> bool {
    [&self.title, &self.value, &self.description]
      .into_iter()
      .flatten()
      .any(|text| !text.trim().is_empty())
  }
}

pub(crate) fn fingerprint(role: &Role, label: Option<&str>) -> Fingerprint {
  let mut hasher = DefaultHasher::new();
  role.hash(&mut hasher);
  label.hash(&mut hasher);
  Fingerprint(hasher.finish())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WalkBounds {
  Read,
  Skip,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Liveness {
  Alive,
  Gone,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Settable {
  Yes,
  No,
  Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[allow(dead_code, reason = "each backend uses one variant")]
pub(crate) enum ActionNames {
  Ax,
  Hidden,
}

pub(crate) trait AxRead {
  type Handle: Clone + Eq + Hash;

  fn window_root(&mut self, window: &Window) -> Result<Self::Handle, Error>;
  fn walk_node(
    &mut self,
    handle: &Self::Handle,
    bounds: WalkBounds,
    max_children: u32,
  ) -> Result<(AxProps, Vec<Self::Handle>), Error>;
  fn props(&mut self, handle: &Self::Handle) -> Result<AxProps, Error>;
  fn liveness(&mut self, handle: &Self::Handle) -> Liveness;
  fn focused_within(&mut self, handle: &Self::Handle) -> Option<Self::Handle>;
  fn value_settable(&mut self, handle: &Self::Handle) -> Settable;
}

#[cfg(test)]
pub(crate) mod fake;
