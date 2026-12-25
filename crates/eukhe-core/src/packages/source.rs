use std::path::{Path, PathBuf};

use eukhe_bend::rules::package_source as rules;

/// Scope a package source belongs to: user settings, project settings, or an
/// ephemeral resolve-only scope (temporary sources are never persisted).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum SourceScope {
  User,
  Project,
  Temporary,
}

/// Persisted settings scope for package sources.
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

/// A parsed `npm:` source.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NpmSource {
  /// The spec with the `npm:` prefix removed (`@scope/pkg@1.2.3`).
  pub spec: String,
  pub name: String,
  /// True when the spec pins a version; pinned packages never auto-update.
  pub pinned: bool,
}

/// A parsed git source (subset of the hosted-git-info forms; the generic
/// fallback covers every host containing a dot or `localhost`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitSource {
  /// Clone URL, always valid for `git clone` (no ref suffix).
  pub repo: String,
  /// Git host domain (`github.com`).
  pub host: String,
  /// Repository path (`user/repo`).
  pub path: String,
  /// Optional ref (branch, tag, or commit).
  pub r#ref: Option<String>,
  /// True when a ref was specified; pinned packages never auto-update.
  pub pinned: bool,
}

/// A local filesystem source.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalSource {
  pub path: String,
}

/// The parsed form of a package source string.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ParsedSource {
  Npm(NpmSource),
  Git(GitSource),
  Local(LocalSource),
}

/// A package source parse error names the rejected part and defect.
pub use rules::{Defect as SourceDefect, Part as SourcePart};

/// A package source that has a recognized npm/git shape but carries a part
/// that could escape the install root or be read as a command-line option.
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

/// Parse a package source into a git source.
///
/// Rules: with the `git:` prefix every historical shorthand form is accepted;
/// without it only explicit protocol URLs parse as git. `Ok(None)` means the
/// source has no git shape; a git-shaped source whose host, path, ref, or
/// clone URL could escape the install root or act as a git option is an
/// error.
///
/// # Errors
///
/// Returns a [`SourceParseError`] naming the rejected part.
pub fn parse_git_url(source: &str) -> Result<Option<GitSource>, SourceParseError> {
  rules::git(source)
    .map(|git| git.map(GitSource::from))
    .map_err(|flaw| rejection(source, flaw))
}

/// Parse an npm spec into name and optional pinned version.
pub fn parse_npm_spec(spec: &str) -> (String, Option<String>) {
  rules::npm_spec(spec)
}

/// Parse a raw package source string.
///
/// # Errors
///
/// Returns a [`SourceParseError`] when an `npm:` spec or a git-shaped source
/// carries a part that could escape its install root or be read as a
/// command-line option; such sources never fall back to another kind.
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

/// Lexical absolutization (node `path.resolve`): joins onto the base and
/// collapses `.`/`..` without touching the filesystem.
pub fn lexical_resolve(base: &Path, input: &str) -> PathBuf {
  eukhe_docs::lexical_normalize(&base.join(input))
}

/// node `path.relative` over pre-resolved absolute paths.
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
