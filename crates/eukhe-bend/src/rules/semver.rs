use crate::wire::Writer;
use crate::{Entry, Error};

/// The release of a commit, or why it has none.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Release {
  /// The workspace version is no version `major.minor.patch`.
  NoVersion,
  /// The workspace version is `X.Y.Z` with `Z` above 0: no series start.
  NoSeriesStart,
  /// The next release of the series, `next`, is not newer than the version
  /// tags `newer` (in the order given): a tag of a newer series.
  Behind { next: String, newer: Vec<String> },
  /// The release: its version, its tag and its title.
  Ready {
    version: String,
    tag: String,
    title: String,
  },
}

/// The release of a commit whose workspace version is `workspace`, with the
/// repository's tags `tags` (`Sv.Rel.release`).
///
/// # Errors
///
/// [`Error::Wire`] with [`crate::WireError::Rejected`] when a read text
/// holds more than 6 digits in a row (or a text is past the wire's
/// bounds); else only from an inconsistent build (see
/// [`crate::expect_core`]).
pub fn release(workspace: &str, tags: &[&str]) -> Result<Release, Error> {
  let mut request = Writer::new();
  request.tag(0).str(workspace).count(tags.len());
  for tag in tags {
    request.str(tag);
  }
  Entry::Semver.query(&mut request, |reply| {
    Ok(match reply.tag_of(4, "a release reply")? {
      0 => Release::NoVersion,
      1 => Release::NoSeriesStart,
      2 => {
        let next = reply.str()?.to_string();
        let newer = reply.list(crate::wire::read_string)?;
        Release::Behind { next, newer }
      }
      _ => Release::Ready {
        version: reply.str()?.to_string(),
        tag: reply.str()?.to_string(),
        title: reply.str()?.to_string(),
      },
    })
  })
}

/// How a release version relates to the workspace's series.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Series {
  /// The release version is no version `major.minor.patch`.
  NoVersion,
  /// It is not of the workspace's series (or the workspace version is no
  /// version).
  Other,
  /// It is a version of the workspace's series.
  Of,
}

/// Whether `release` names a version of the series of the workspace version
/// `workspace` (`Sv.Ver.parse`, `Sv.Ver.in_series`).
///
/// # Errors
///
/// As [`release`].
pub fn series(workspace: &str, release: &str) -> Result<Series, Error> {
  let mut request = Writer::new();
  request.tag(1).str(workspace).str(release);
  Entry::Semver.query(&mut request, |reply| {
    reply.choice(
      "a series reply",
      &[Series::NoVersion, Series::Other, Series::Of],
    )
  })
}

#[cfg(test)]
#[path = "semver_tests.rs"]
mod tests;
