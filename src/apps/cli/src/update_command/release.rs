use std::path::Path;
use std::time::Duration;

use anyhow::{anyhow, bail, Context, Result};
use base64::Engine as _;
use eukhe_bend::rules::semver::{series, Series};
use sha2::{Digest, Sha256};
use tokio::io::AsyncWriteExt;

const READ_TIMEOUT: Duration = Duration::from_secs(60);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(30);

pub(super) const PLATFORM: Option<&str> = if cfg!(all(target_os = "linux", target_arch = "x86_64"))
{
  Some("linux-x64")
} else if cfg!(all(target_os = "linux", target_arch = "aarch64")) {
  Some("linux-arm64")
} else if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
  Some("darwin-arm64")
} else {
  None
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Release {
  pub version: String,
  pub tag: String,
}

impl Release {
  pub(super) fn archive(&self, platform: &str) -> String {
    format!("eukhe-{}-{platform}.tar.xz", self.version)
  }
}

#[derive(serde::Deserialize)]
struct ReleaseJson {
  version: String,
  tag: String,
}

#[derive(serde::Deserialize)]
struct PinJson {
  version: String,
  assets: std::collections::BTreeMap<String, PinAsset>,
}

#[derive(serde::Deserialize)]
struct PinAsset {
  #[serde(flatten)]
  gz: PinArchive,
  xz: Option<PinArchive>,
}

#[derive(serde::Deserialize)]
struct PinArchive {
  url: String,
  hash: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Pin {
  Same,
  OtherVersion(String),
  Unavailable(String),
}

pub(super) struct Releases {
  http: reqwest::Client,
  base: String,
  pin: String,
}

impl Releases {
  pub(super) fn new(base: &str, pin: &str, running: &str) -> Result<Self> {
    let http = reqwest::Client::builder()
      .user_agent(format!("eukhe/{running}"))
      .connect_timeout(CONNECT_TIMEOUT)
      .read_timeout(READ_TIMEOUT)
      .build()
      .context("cannot start the HTTP client")?;
    Ok(Self {
      http,
      base: base.trim_end_matches('/').to_string(),
      pin: pin.to_string(),
    })
  }

  async fn read_pin(&self) -> Result<PinJson, String> {
    let url = &self.pin;
    let body = self
      .get(url)
      .await
      .map_err(|error| format!("{error:#}"))?
      .bytes()
      .await
      .map_err(|error| format!("cannot read {url}: {error}"))?;
    serde_json::from_slice(&body).map_err(|error| format!("{url} is not a release.json: {error}"))
  }

  #[tracing::instrument(skip_all, fields(file))]
  pub(super) async fn pin(&self, release: &Release, file: &str, sha256: &str) -> Result<Pin> {
    let url = &self.pin;
    let json = match self.read_pin().await {
      Ok(json) => json,
      Err(reason) => return Ok(Pin::Unavailable(reason)),
    };
    if json.version != release.version {
      return Ok(Pin::OtherVersion(json.version));
    }
    let Some(hash) = json
      .assets
      .into_values()
      .flat_map(|asset| std::iter::once(asset.gz).chain(asset.xz))
      .find(|archive| archive.url.rsplit('/').next() == Some(file))
      .map(|archive| archive.hash)
    else {
      return Err(::core::convert::Into::into(anyhow!(
        "{url} pins {} without a hash for {file}",
        release.version
      )));
    };
    let Some(pinned) = hash.strip_prefix("sha256-").and_then(|digest| {
      base64::engine::general_purpose::STANDARD
        .decode(digest)
        .ok()
    }) else {
      return Err(::core::convert::Into::into(anyhow!(
        "{url} pins {file} with a malformed hash {hash:?}"
      )));
    };
    let listed: Vec<u8> = (0..sha256.len())
      .step_by(2)
      .map(|at| u8::from_str_radix(&sha256[at..at + 2], 16))
      .collect::<Result<_, _>>()
      .with_context(|| format!("SHA256SUMS lists {file} with a malformed sum {sha256:?}"))?;
    if pinned != listed {
      bail!("{file}: the hash differs from {url}\n  pinned     {hash}\n  SHA256SUMS {sha256}");
    }
    Ok(Pin::Same)
  }

  #[tracing::instrument(skip_all)]
  pub(super) async fn latest(&self) -> Result<Release> {
    let url = format!("{}/latest/download/release.json", self.base);
    let body = self
      .get(&url)
      .await?
      .bytes()
      .await
      .with_context(|| format!("cannot read {url}"))?;
    let json: ReleaseJson =
      serde_json::from_slice(&body).with_context(|| format!("{url} is not a release.json"))?;
    let version_ok = matches!(series(&json.version, &json.version), Ok(Series::Of));
    if !version_ok || json.tag != format!("eukhe-v{}", json.version) {
      bail!(
        "{url} names no release version: version {:?}, tag {:?}",
        json.version,
        json.tag
      );
    }
    Ok(Release {
      version: json.version,
      tag: json.tag,
    })
  }

  #[tracing::instrument(skip_all, fields(file))]
  pub(super) async fn checksum(&self, release: &Release, file: &str) -> Result<String> {
    let url = format!("{}/download/{}/SHA256SUMS", self.base, release.tag);
    let sums = self
      .get(&url)
      .await?
      .text()
      .await
      .with_context(|| format!("cannot read {url}"))?;
    let listed = sums.lines().find_map(|line| {
      let (sum, name) = line.split_once(char::is_whitespace)?;
      (name.trim_start().trim_start_matches('*') == file).then(|| sum.to_ascii_lowercase())
    });
    let Some(sum) = listed else {
      bail!("{file} is not listed in {url}")
    };
    if sum.len() == 64 && sum.bytes().all(|b| b.is_ascii_hexdigit()) {
      Ok(sum)
    } else {
      bail!("SHA256SUMS lists {file} with a malformed sum {sum:?}")
    }
  }

  #[tracing::instrument(skip_all, fields(file))]
  pub(super) async fn download(
    &self,
    release: &Release,
    file: &str,
    sha256: &str,
    target: &Path,
  ) -> Result<()> {
    let url = format!("{}/download/{}/{file}", self.base, release.tag);
    let mut response = self.get(&url).await?;
    let mut out = tokio::fs::File::create(target)
      .await
      .with_context(|| format!("cannot create {}", target.display()))?;
    let mut hasher = Sha256::new();
    while let Some(chunk) = response
      .chunk()
      .await
      .with_context(|| format!("download of {url} interrupted"))?
    {
      hasher.update(&chunk);
      out
        .write_all(&chunk)
        .await
        .with_context(|| format!("cannot write {}", target.display()))?;
    }
    out
      .sync_all()
      .await
      .with_context(|| format!("cannot write {}", target.display()))?;
    let actual = format!("{:x}", hasher.finalize());
    if actual != sha256 {
      bail!("checksum mismatch for {file}\n  expected {sha256} (SHA256SUMS)\n  actual   {actual}");
    }
    Ok(())
  }

  async fn get(&self, url: &str) -> Result<reqwest::Response> {
    let response = self
      .http
      .get(url)
      .send()
      .await
      .with_context(|| format!("cannot reach {url}"))?;
    let status = response.status();
    if !status.is_success() {
      bail!("{url} answered HTTP {}", status.as_u16());
    }
    Ok(response)
  }
}
