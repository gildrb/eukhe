use std::path::{Path, PathBuf};

use anyhow::{anyhow, Result};
use eukhe_types::platform::transport::{
  bind_transport, is_addressable, TransportListener, ENDPOINTS_ARE_FILES,
};
use sha2::Digest as _;

use super::socket_dir::prepare_socket_dir;

const SHORT_DIR: &str = "sock";

/// # Errors
#[tracing::instrument(skip_all, fields(path = %path.display()))]
pub async fn bind_endpoint(path: &Path) -> Result<Box<dyn TransportListener>> {
  if is_addressable(path) {
    let listener = bind_transport(path, eukhe_bend::rules::fsmode::peer_verdict).await?;
    restrict(path)?;
    return Ok(listener);
  }
  match std::fs::symlink_metadata(path) {
    Ok(_) => return Err(std::io::Error::from(std::io::ErrorKind::AddrInUse).into()),
    Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
    Err(error) => return Err(error.into()),
  }
  let endpoint = short_endpoint(path)?;
  remove_if_present(&endpoint)?;
  let listener = bind_transport(&endpoint, eukhe_bend::rules::fsmode::peer_verdict).await?;
  restrict(&endpoint)?;
  if let Err(error) = std::os::unix::fs::symlink(&endpoint, path) {
    drop(listener);
    remove_if_present(&endpoint)?;
    return Err(anyhow::Error::from(error).context(format!(
      "link {} to its endpoint {}",
      path.display(),
      endpoint.display()
    )));
  }
  Ok(listener)
}

/// # Errors
pub fn short_endpoint(path: &Path) -> Result<PathBuf> {
  let (Some(dir), Some(file_name)) = (path.parent(), path.file_name()) else {
    return Err(anyhow!("the endpoint {} has no directory", path.display()));
  };
  let canonical = std::fs::canonicalize(dir)?.join(file_name);
  let digest = sha2::Sha256::digest(canonical.as_os_str().as_encoded_bytes());
  let name = digest[..8]
    .iter()
    .fold(String::with_capacity(16), |mut name, byte| {
      use std::fmt::Write as _;
      let _ = write!(name, "{byte:02x}");
      name
    });
  let fallback = Path::new("/tmp").join(format!(
    "eukhe-{}",
    eukhe_types::platform::access::current_uid()
  ));
  let base = [eukhe_types::platform::daemon_socket::socket_dir(), fallback]
    .into_iter()
    .find(|base| is_addressable(&base.join(SHORT_DIR).join(&name)))
    .ok_or_else(|| anyhow!("no socket dir is short enough for {}", path.display()))?;
  let short_dir = base.join(SHORT_DIR);
  prepare_socket_dir(&base)?;
  prepare_socket_dir(&short_dir)?;
  Ok(short_dir.join(name))
}

/// # Errors
pub fn remove_link(path: &Path) -> std::io::Result<()> {
  if ENDPOINTS_ARE_FILES {
    let endpoint = eukhe_types::platform::transport::endpoint_behind(path);
    if eukhe_types::platform::endpoints::is_socket_file(&endpoint) {
      remove_if_present(&endpoint)?;
    }
  }
  remove_if_present(path)
}

fn restrict(path: &Path) -> Result<()> {
  if ENDPOINTS_ARE_FILES {
    super::restrict_file(path)
      .map_err(|error| anyhow!("set mode 0600 on the socket {}: {error}", path.display()))?;
  }
  Ok(())
}

fn remove_if_present(path: &Path) -> std::io::Result<()> {
  match std::fs::remove_file(path) {
    Ok(()) => Ok(()),
    Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
    Err(error) => Err(error),
  }
}
