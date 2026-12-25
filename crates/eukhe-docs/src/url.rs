use std::path::PathBuf;

use eukhe_bend::wire::WireError;
use eukhe_bend::{decide, Entry};

/// The schemes the `read` tool serves.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Scheme {
  /// `agent://<name|id>`: a subagent's chat.
  Agent,
  /// `skill://<name>/<path>`: a file under a skill's directory; the bare
  /// name is its `SKILL.md`.
  Skill,
  /// `memory://`, `memory://<id>`, `memory://<id>/<n>`: the chat memory's
  /// view, a message whole, a line.
  Memory,
  /// `mcp://<server>`, `mcp://<server>/<uri>`: an MCP server's resource
  /// listing, one resource. The `<uri>` is the server's, opaque: no
  /// segment walk.
  Mcp,
  /// `repo://<path>`: a file under the workspace root.
  Repo,
  /// `ssh://<host>/<path>`: a file on a host the user allows, read
  /// through the user's own `ssh` ([`Url::remote`]).
  Ssh,
}

impl Scheme {
  /// Every scheme, in the order the messages name them.
  pub const ALL: [Self; 6] = [
    Self::Agent,
    Self::Skill,
    Self::Memory,
    Self::Mcp,
    Self::Repo,
    Self::Ssh,
  ];

  /// The scheme's name, without `://`.
  #[must_use]
  pub const fn name(self) -> &'static str {
    match self {
      Self::Agent => "agent",
      Self::Skill => "skill",
      Self::Memory => "memory",
      Self::Mcp => "mcp",
      Self::Repo => "repo",
      Self::Ssh => "ssh",
    }
  }
}

/// Why an internal URL is not served; the message is model-facing.
#[derive(Clone, Debug, Eq, PartialEq, thiserror::Error)]
pub enum UrlError {
  /// The scheme is not one of [`Scheme::ALL`].
  #[error(
        "Unknown scheme {scheme}://; read serves agent://, skill://, memory://, mcp://, repo://, and ssh://"
    )]
  UnknownScheme {
    /// Lowercase scheme without punctuation.
    scheme: String,
  },
  /// The path goes above the root of its scheme.
  #[error("{scheme}://{path} goes above the root of {scheme}://; `..` cannot leave it")]
  Escapes {
    /// The URL's scheme.
    scheme: &'static str,
    /// The rejected path, as written.
    path: String,
  },
  /// The path stays under its root as written, but its real path (a
  /// symlink followed) is outside the root's real path.
  #[error("{scheme}://{path} resolves outside the root of {scheme}:// through a symlink")]
  Leaves {
    /// The URL's scheme.
    scheme: &'static str,
    /// The rejected path, as written.
    path: String,
  },
  /// The host of an `ssh://` URL is not a plain host name: empty, a
  /// leading `-` (an `ssh` option), or a character other than a letter,
  /// a digit, `.`, `-`, `_` and `@`.
  #[error(
        "ssh://{host}/ does not name a host; write ssh://<host>/<path> with a host of letters, digits, `.`, `-`, `_` and `@` (set ports and options in ~/.ssh/config)"
    )]
  Host {
    /// The rejected host, as written.
    host: String,
  },
}

/// Where a file-backed URL's names lead: the file or directory, and the
/// root its real path must stay under.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Located {
  pub root: PathBuf,
  pub path: PathBuf,
}

/// Where an `ssh://` URL's names lead on the remote host.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Remote<'a> {
  /// The host as written (`box`, `user@box`).
  pub host: &'a str,
  /// The path the remote read gets: absolute (`/etc/hosts`), or relative
  /// to the remote home (`notes/a.md`; `.` for the home).
  pub path: String,
}

/// One segment of a URL path.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Segment<'a> {
  /// A name: one level down.
  Name(&'a str),
  /// `..`: one level up.
  Up,
  /// `.` or an empty segment: no move.
  Here,
}

/// An internal URL: its scheme and its path as written.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Url<'a> {
  pub scheme: Scheme,
  pub path: &'a str,
}

impl<'a> Url<'a> {
  /// The URL `authored` names: `None` when it has no `scheme://`, an
  /// error when the scheme is not served.
  ///
  /// # Errors
  ///
  /// [`UrlError::UnknownScheme`].
  #[must_use]
  pub fn parse(authored: &'a str) -> Option<Result<Self, UrlError>> {
    let scheme = scheme_of(authored)?;
    let path = &authored[scheme.len() + "://".len()..];
    Some(
      Scheme::ALL
        .into_iter()
        .find(|known| known.name() == scheme)
        .map(|scheme| Url { scheme, path })
        .ok_or(UrlError::UnknownScheme { scheme }),
    )
  }

  /// The names under the root `path` reaches, root first.
  ///
  /// # Errors
  ///
  /// [`UrlError::Escapes`] when a `..` goes above the root.
  pub fn names(self) -> Result<Vec<&'a str>, UrlError> {
    walk(self.path).ok_or_else(|| self.escapes())
  }

  /// The host and remote path of an `ssh://<host>/<path>` URL. The path
  /// is walked like every URL path. Its root is the remote `/`; when its
  /// first segment is `~`, the root is the remote home and the path is
  /// relative to it.
  ///
  /// # Errors
  ///
  /// [`UrlError::Host`] when the host is not a plain host name;
  /// [`UrlError::Escapes`] when a `..` goes above the root.
  pub fn remote(self) -> Result<Remote<'a>, UrlError> {
    let (host, rest) = self.path.split_once('/').unwrap_or((self.path, ""));
    let plain = !host.is_empty()
      && !host.starts_with('-')
      && host
        .bytes()
        .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'_' | b'@'));
    if !plain {
      return Err(UrlError::Host {
        host: host.to_owned(),
      });
    }
    let home = rest
      .strip_prefix('~')
      .filter(|under| under.is_empty() || under.starts_with('/'));
    let path = match home {
      Some(under) => {
        let Some(names) = walk(under) else {
          return Err(::core::convert::Into::into(self.escapes()));
        };
        if names.is_empty() {
          ".".to_owned()
        } else {
          names.join("/")
        }
      }
      None => format!("/{}", walk(rest).ok_or_else(|| self.escapes())?.join("/")),
    };
    Ok(Remote { host, path })
  }

  fn escapes(self) -> UrlError {
    UrlError::Escapes {
      scheme: self.scheme.name(),
      path: self.path.to_owned(),
    }
  }
}

/// The names `path` reaches under its root, root first; `None` when a
/// `..` goes above the root (`resolve` in `bend/tools.bend` section 3, run
/// as the compiled Bend core: a name crosses as its segment's index).
fn walk(path: &str) -> Option<Vec<&str>> {
  let segments: Vec<Segment<'_>> = segments(path).collect();
  resolve(&segments)
}

fn resolve<'a>(segments: &[Segment<'a>]) -> Option<Vec<&'a str>> {
  decide(
    Entry::Tools,
    |writer| {
      writer.count(segments.len());
      for (index, segment) in (0u64..).zip(segments) {
        writer.nat(match segment {
          Segment::Up => 0,
          Segment::Here => 1,
          Segment::Name(_) => 2 + index,
        });
      }
    },
    |reader| {
      if !reader.maybe()? {
        return Ok(None);
      }
      let count = reader.count()?;
      let bound = u32::try_from(segments.len()).unwrap_or(u32::MAX);
      let mut names = Vec::with_capacity(count);
      for _ in 0..count {
        let at = reader.tag_of(bound, "a segment index")?;
        let name = usize::try_from(at)
          .ok()
          .and_then(|at| segments.get(at))
          .and_then(|segment| {
            let Segment::Name(name) = segment else {
              return None;
            };
            Some(*name)
          });
        if let Some(name) = name {
          names.push(name);
        } else {
          {
            return Err(WireError::Malformed {
              at: 0,
              expected: "the index of a name segment",
            });
          }
        }
      }
      names.reverse();
      Ok(Some(names))
    },
  )
}

/// The segments of a URL path, in order.
pub(crate) fn segments(path: &str) -> impl Iterator<Item = Segment<'_>> {
  path.split('/').map(|segment| match segment {
    "" | "." => Segment::Here,
    ".." => Segment::Up,
    name => Segment::Name(name),
  })
}

/// The lowercase scheme of a `scheme://` input (RFC 3986 scheme syntax).
pub(crate) fn scheme_of(input: &str) -> Option<String> {
  let (scheme, _) = input.split_once("://")?;
  let mut bytes = scheme.bytes();
  let valid = bytes
    .next()
    .is_some_and(|first| first.is_ascii_alphabetic())
    && bytes.all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'+' | b'.' | b'-'));
  valid.then(|| scheme.to_ascii_lowercase())
}

#[cfg(test)]
#[path = "url_tests.rs"]
mod tests;
