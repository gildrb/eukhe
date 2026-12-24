use std::path::PathBuf;

use eukhe_bend::wire::WireError;
use eukhe_bend::{decide, Entry};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Scheme {
  Agent,
  Skill,
  Memory,
  Mcp,
  Repo,
  Ssh,
}

impl Scheme {
  pub const ALL: [Self; 6] = [
    Self::Agent,
    Self::Skill,
    Self::Memory,
    Self::Mcp,
    Self::Repo,
    Self::Ssh,
  ];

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

#[derive(Clone, Debug, Eq, PartialEq, thiserror::Error)]
pub enum UrlError {
  #[error(
        "Unknown scheme {scheme}://; read serves agent://, skill://, memory://, mcp://, repo://, and ssh://"
    )]
  UnknownScheme { scheme: String },
  #[error("{scheme}://{path} goes above the root of {scheme}://; `..` cannot leave it")]
  Escapes { scheme: &'static str, path: String },
  #[error("{scheme}://{path} resolves outside the root of {scheme}:// through a symlink")]
  Leaves { scheme: &'static str, path: String },
  #[error(
        "ssh://{host}/ does not name a host; write ssh://<host>/<path> with a host of letters, digits, `.`, `-`, `_` and `@` (set ports and options in ~/.ssh/config)"
    )]
  Host { host: String },
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Located {
  pub root: PathBuf,
  pub path: PathBuf,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Remote<'a> {
  pub host: &'a str,
  pub path: String,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Segment<'a> {
  Name(&'a str),
  Up,
  Here,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Url<'a> {
  pub scheme: Scheme,
  pub path: &'a str,
}

impl<'a> Url<'a> {
  /// # Errors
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

  /// # Errors
  pub fn names(self) -> Result<Vec<&'a str>, UrlError> {
    walk(self.path).ok_or_else(|| self.escapes())
  }

  /// # Errors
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
        let names = walk(under).ok_or_else(|| self.escapes())?;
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
          .and_then(|segment| match segment {
            Segment::Name(name) => Some(*name),
            Segment::Up | Segment::Here => None,
          });
        match name {
          Some(name) => names.push(name),
          None => {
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

pub(crate) fn segments(path: &str) -> impl Iterator<Item = Segment<'_>> {
  path.split('/').map(|segment| match segment {
    "" | "." => Segment::Here,
    ".." => Segment::Up,
    name => Segment::Name(name),
  })
}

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
mod tests {
  use super::*;

  fn names(authored: &str) -> Option<Result<Vec<&str>, UrlError>> {
    Url::parse(authored).map(|url| url.and_then(Url::names))
  }

  #[test]
  fn parses_known_schemes_and_rejects_the_rest() {
    assert_eq!(
      [
        names("repo://src/./lib.rs"),
        names("REPO://a/b/../c"),
        names("memory://"),
        names("skill://s/../t/x.md"),
        names("sftp://host/etc"),
        names("src/a.rs"),
        names("C:/x"),
      ],
      [
        Some(Ok(vec!["src", "lib.rs"])),
        Some(Ok(vec!["a", "c"])),
        Some(Ok(vec![])),
        Some(Ok(vec!["t", "x.md"])),
        Some(Err(UrlError::UnknownScheme {
          scheme: "sftp".to_owned()
        })),
        None,
        None,
      ]
    );
  }

  #[test]
  fn rejects_a_path_above_its_root() {
    assert_eq!(
      [
        names("repo://../x"),
        names("repo://a/../../x"),
        names("agent:///.."),
      ],
      [
        Some(Err(UrlError::Escapes {
          scheme: "repo",
          path: "../x".to_owned()
        })),
        Some(Err(UrlError::Escapes {
          scheme: "repo",
          path: "a/../../x".to_owned()
        })),
        Some(Err(UrlError::Escapes {
          scheme: "agent",
          path: "/..".to_owned()
        })),
      ]
    );
  }

  fn remote(authored: &str) -> Result<Remote<'_>, UrlError> {
    Url::parse(authored).expect("a URL").and_then(Url::remote)
  }

  fn at<'a>(host: &'a str, path: &str) -> Remote<'a> {
    Remote {
      host,
      path: path.to_owned(),
    }
  }

  #[test]
  fn an_ssh_url_names_a_host_and_a_path_under_slash_or_the_home() {
    assert_eq!(
      [
        remote("ssh://box/etc/hosts"),
        remote("SSH://me@box.lan/a/./b//c/../d"),
        remote("ssh://box"),
        remote("ssh://box/"),
        remote("ssh://box/~"),
        remote("ssh://box/~/notes/a.md"),
        remote("ssh://box/~notes/a.md"),
        remote("ssh://box/a/~/b"),
        remote("ssh://box/~/-rf"),
        remote("ssh://box/x'; rm -rf ~ #"),
      ],
      [
        at("box", "/etc/hosts"),
        at("me@box.lan", "/a/b/d"),
        at("box", "/"),
        at("box", "/"),
        at("box", "."),
        at("box", "notes/a.md"),
        at("box", "/~notes/a.md"),
        at("box", "/a/~/b"),
        at("box", "-rf"),
        at("box", "/x'; rm -rf ~ #"),
      ]
      .map(Ok)
    );
  }

  #[test]
  fn an_ssh_url_rejects_an_option_or_shell_text_as_host_and_a_path_above_its_root() {
    let host = |host: &str| {
      Err(UrlError::Host {
        host: host.to_owned(),
      })
    };
    let escapes = |path: &str| {
      Err(UrlError::Escapes {
        scheme: "ssh",
        path: path.to_owned(),
      })
    };
    assert_eq!(
      [
        remote("ssh:///etc/hosts"),
        remote("ssh://-oProxyCommand=touch%20x/etc"),
        remote("ssh://box;id/etc"),
        remote("ssh://$(id)/etc"),
        remote("ssh://box id/etc"),
        remote("ssh://`id`/etc"),
        remote("ssh://box:22/etc"),
        remote("ssh://box/../etc"),
        remote("ssh://box/~/../etc"),
        remote("ssh://box/~/a/../../b"),
      ],
      [
        host(""),
        host("-oProxyCommand=touch%20x"),
        host("box;id"),
        host("$(id)"),
        host("box id"),
        host("`id`"),
        host("box:22"),
        escapes("box/../etc"),
        escapes("box/~/../etc"),
        escapes("box/~/a/../../b"),
      ]
    );
  }
}
