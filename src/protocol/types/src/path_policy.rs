use std::ffi::OsString;
use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};

pub const MAX_LINKS: usize = 40;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PathClass {
  Inside,
  Outside,
  Protected,
  Secret,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PathRule {
  Tree(PathBuf),
  Dir(PathBuf),
  Named(OsString),
}

impl PathRule {
  fn real(self, resolve: fn(&Path) -> RealPath) -> Self {
    match self {
      Self::Tree(path) => Self::Tree(resolve(&path).into_path()),
      Self::Dir(path) => Self::Dir(resolve(&path).into_path()),
      Self::Named(name) => Self::Named(name),
    }
  }

  #[must_use]
  pub fn entry(&self) -> Option<&Path> {
    let (Self::Tree(path) | Self::Dir(path)) = self else {
      return None;
    };
    Some(path)
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum OwnKind {
  Config,
  SessionRecord,
  CheckFile,
}

impl OwnKind {
  #[must_use]
  pub fn why(self) -> &'static str {
    match self {
      Self::Config => "eukhe's own config and credentials",
      Self::SessionRecord => "the session record",
      Self::CheckFile => "the protected files of a check under acceptance",
    }
  }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OwnPath {
  Tree(PathBuf),
  Dir(PathBuf),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OwnRule {
  pub path: OwnPath,
  pub kind: OwnKind,
}

impl OwnRule {
  fn real(self, resolve: fn(&Path) -> RealPath) -> Self {
    let path = match self.path {
      OwnPath::Tree(path) => OwnPath::Tree(resolve(&path).into_path()),
      OwnPath::Dir(path) => OwnPath::Dir(resolve(&path).into_path()),
    };
    Self { path, ..self }
  }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{} is part of {}; no agent may write it", path.display(), kind.why())]
pub struct OwnWrite {
  pub path: PathBuf,
  pub kind: OwnKind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PathPolicy {
  roots: Vec<PathBuf>,
  protected: Vec<PathRule>,
  secret: Vec<PathBuf>,
  own: Vec<OwnRule>,
}

enum Part {
  Root,
  Up,
  Name(OsString),
}

fn push_parts(stack: &mut Vec<Part>, path: &Path) {
  stack.extend(
    path
      .components()
      .rev()
      .filter_map(|component| match component {
        Component::Prefix(_) | Component::RootDir => Some(Part::Root),
        Component::CurDir => None,
        Component::ParentDir => Some(Part::Up),
        Component::Normal(name) => Some(Part::Name(name.to_os_string())),
      }),
  );
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RealPath {
  path: PathBuf,
  looped: bool,
}

impl RealPath {
  #[must_use]
  pub fn path(&self) -> &Path {
    &self.path
  }

  #[must_use]
  pub fn looped(&self) -> bool {
    self.looped
  }

  #[must_use]
  pub fn into_path(self) -> PathBuf {
    self.path
  }
}

#[must_use]
pub fn resolve_with(absolute: &Path, link_target: impl Fn(&Path) -> Option<PathBuf>) -> RealPath {
  let mut stack = Vec::new();
  push_parts(&mut stack, absolute);
  let mut path = PathBuf::new();
  let mut links = 0;
  let mut looped = false;
  while let Some(part) = stack.pop() {
    match part {
      Part::Root => path = PathBuf::from("/"),
      Part::Up => {
        path.pop();
      }
      Part::Name(name) => {
        let next = path.join(name);
        match link_target(&next) {
          Some(target) if links < MAX_LINKS => {
            links += 1;
            push_parts(&mut stack, &target);
          }
          Some(_) => {
            looped = true;
            path = next;
          }
          None => path = next,
        }
      }
    }
  }
  RealPath { path, looped }
}

impl PathPolicy {
  #[must_use]
  pub fn resolve_with(
    roots: Vec<PathBuf>,
    protected: Vec<PathRule>,
    secret: Vec<PathBuf>,
    own: Vec<OwnRule>,
    resolve: fn(&Path) -> RealPath,
  ) -> Self {
    let real_path = |path: PathBuf| resolve(&path).into_path();
    Self {
      roots: roots.into_iter().map(real_path).collect(),
      protected: protected
        .into_iter()
        .map(|rule| rule.real(resolve))
        .collect(),
      secret: secret.into_iter().map(real_path).collect(),
      own: own.into_iter().map(|rule| rule.real(resolve)).collect(),
    }
  }

  #[must_use]
  pub fn own(&self) -> &[OwnRule] {
    &self.own
  }

  #[must_use]
  pub fn roots(&self) -> &[PathBuf] {
    &self.roots
  }

  #[must_use]
  pub fn protected(&self) -> &[PathRule] {
    &self.protected
  }

  #[must_use]
  pub fn secret(&self) -> &[PathBuf] {
    &self.secret
  }

  #[must_use]
  pub fn ancestor_of_secret_of_resolved(&self, resolved: &RealPath) -> bool {
    let real = resolved.path();
    self
      .secret
      .iter()
      .any(|entry| entry != real && entry.starts_with(real))
  }
}
