use eukhe_bend::rules::semver::{series, Series};

pub(crate) const SHORT_COMMIT_LEN: usize = 12;

pub(crate) const DEV_SUFFIX: &str = "-dev";

#[derive(Debug, thiserror::Error)]
pub(crate) enum ReleaseVersionError {
  #[error("EUKHE_RELEASE_VERSION {release:?} is not a version major.minor.patch")]
  NoVersion { release: String },
  #[error(
    "EUKHE_RELEASE_VERSION {release} is not of the series of the workspace version {workspace}"
  )]
  OtherSeries { release: String, workspace: String },
  #[error("EUKHE_RELEASE_VERSION {release:?} against the workspace version {workspace}: {source}")]
  Rule {
    release: String,
    workspace: String,
    #[source]
    source: eukhe_bend::Error,
  },
}

pub(crate) fn product_version(
  workspace: &str,
  release: Option<&str>,
) -> Result<String, ReleaseVersionError> {
  let Some(release) = release else {
    return Ok(format!("{workspace}{DEV_SUFFIX}"));
  };
  match series(workspace, release) {
    Ok(Series::Of) => Ok(release.to_string()),
    Ok(Series::NoVersion) => Err(ReleaseVersionError::NoVersion {
      release: release.to_owned(),
    }),
    Ok(Series::Other) => Err(ReleaseVersionError::OtherSeries {
      release: release.to_owned(),
      workspace: workspace.to_owned(),
    }),
    Err(source) => Err(ReleaseVersionError::Rule {
      release: release.to_owned(),
      workspace: workspace.to_owned(),
      source,
    }),
  }
}

pub(crate) enum Source<'a> {
  Commit(&'a str),
  Changed { commit: &'a str, digest: u64 },
  Files { digest: u64 },
}

pub(crate) fn build_id(version: &str, source: &Source<'_>) -> String {
  match source {
    Source::Commit(commit) => format!("{version}+{}", short_commit(commit)),
    Source::Changed { commit, digest } => {
      format!("{version}+{}.dirty.{digest:016x}", short_commit(commit))
    }
    Source::Files { digest } => format!("{version}+src.{digest:016x}"),
  }
}

fn short_commit(rev: &str) -> &str {
  rev.get(..SHORT_COMMIT_LEN).unwrap_or(rev)
}

pub(crate) struct Digest(u64);

impl Digest {
  pub(crate) fn new() -> Self {
    Self(0xcbf2_9ce4_8422_2325)
  }

  pub(crate) fn update(self, bytes: &[u8]) -> Self {
    let length = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
    let value = length
      .to_le_bytes()
      .iter()
      .chain(bytes)
      .fold(self.0, |hash, byte| {
        (hash ^ u64::from(*byte)).wrapping_mul(0x0000_0100_0000_01b3)
      });
    Self(value)
  }

  pub(crate) fn finish(self) -> u64 {
    self.0
  }
}
