use std::path::{Path, PathBuf};

use eukhe_bend::rules::package_source as rules;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum SourceScope {
  User,
  Project,
  Temporary,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UserOrProject {
  User,
  Project,
}

impl UserOrProject {
  #[must_use]
  pub fn as_str(self) -> &'static str {
    if self == UserOrProject::User {
      "user"
    } else {
      "project"
    }
  }
}

impl From<UserOrProject> for SourceScope {
  fn from(scope: UserOrProject) -> Self {
    if scope == UserOrProject::User {
      SourceScope::User
    } else {
      SourceScope::Project
    }
  }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NpmSource {
  pub spec: String,
  pub name: String,
  pub pinned: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitSource {
  pub repo: String,
  pub host: String,
  pub path: String,
  pub r#ref: Option<String>,
  pub pinned: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalSource {
  pub path: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ParsedSource {
  Npm(NpmSource),
  Git(GitSource),
  Local(LocalSource),
}

pub use rules::{Defect as SourceDefect, Part as SourcePart};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceParseError {
  pub input: String,
  pub part: SourcePart,
  pub defect: SourceDefect,
}

impl std::fmt::Display for SourceParseError {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    f.write_str(&rules::error_text(
      &self.input,
      rules::Flaw {
        part: self.part,
        defect: self.defect,
      },
    ))
  }
}

impl std::error::Error for SourceParseError {}

fn rejection(input: &str, flaw: rules::Flaw) -> SourceParseError {
  SourceParseError {
    input: input.to_string(),
    part: flaw.part,
    defect: flaw.defect,
  }
}

impl From<rules::Git> for GitSource {
  fn from(git: rules::Git) -> Self {
    GitSource {
      repo: git.repo,
      host: git.host,
      path: git.path,
      r#ref: git.r#ref,
      pinned: git.pinned,
    }
  }
}

/// # Errors
pub fn parse_git_url(source: &str) -> Result<Option<GitSource>, SourceParseError> {
  rules::git(source)
    .map(|git| git.map(GitSource::from))
    .map_err(|flaw| rejection(source, flaw))
}

pub fn parse_npm_spec(spec: &str) -> (String, Option<String>) {
  rules::npm_spec(spec)
}

/// # Errors
pub fn parse_source(source: &str) -> Result<ParsedSource, SourceParseError> {
  Ok(
    match rules::source(source).map_err(|flaw| rejection(source, flaw))? {
      rules::Source::Npm(npm) => ParsedSource::Npm(NpmSource {
        spec: npm.spec,
        name: npm.name,
        pinned: npm.pinned,
      }),
      rules::Source::Git(git) => ParsedSource::Git(git.into()),
      rules::Source::Local(path) => ParsedSource::Local(LocalSource { path }),
    },
  )
}

pub fn lexical_resolve(base: &Path, input: &str) -> PathBuf {
  eukhe_docs::lexical_normalize(&base.join(input))
}

pub fn path_relative(from: &Path, to: &Path) -> String {
  let from: Vec<_> = from.components().collect();
  let to: Vec<_> = to.components().collect();
  let shared = from
    .iter()
    .zip(&to)
    .take_while(|(left, right)| left == right)
    .count();
  let mut segments: Vec<String> = Vec::new();
  segments.extend(std::iter::repeat_n("..".to_string(), from.len() - shared));
  segments.extend(
    to[shared..]
      .iter()
      .map(|component| component.as_os_str().to_string_lossy().into_owned()),
  );
  segments.join("/")
}

#[cfg(test)]
#[path = "source_tests.rs"]
mod tests;
