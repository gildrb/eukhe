use crate::wire::Writer;
use crate::{Entry, Error};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Release {
  NoVersion,
  NoSeriesStart,
  Behind {
    next: String,
    newer: Vec<String>,
  },
  Ready {
    version: String,
    tag: String,
    title: String,
  },
}

/// # Errors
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Series {
  NoVersion,
  Other,
  Of,
}

/// # Errors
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
mod tests {
  use super::{release, series, Release, Series};

  #[test]
  fn the_codec_carries_each_question_through_the_core() {
    assert_eq!(
      release("0.10.0", &["eukhe-v0.10.3", "v1.2.3"]).unwrap(),
      Release::Ready {
        version: "0.10.4".to_string(),
        tag: "eukhe-v0.10.4".to_string(),
        title: "Eukhe v0.10.4".to_string(),
      }
    );
    assert_eq!(
      release("0.10.0", &["eukhe-v0.11.3", "eukhe-v0.10.3"]).unwrap(),
      Release::Behind {
        next: "0.10.4".to_string(),
        newer: vec!["eukhe-v0.11.3".to_string()],
      }
    );
    assert_eq!(series("0.10.0", "0.10.7").unwrap(), Series::Of);
  }
}
