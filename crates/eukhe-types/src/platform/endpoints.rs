use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EndpointKind {
  Abstract,
  File,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Listening {
  pub inode: u64,
  pub path: PathBuf,
  pub kind: EndpointKind,
}

#[must_use]
pub fn parse_proc_net_unix(bytes: &[u8]) -> Vec<Listening> {
  const SS_ACCEPTCONN: u32 = 0x0001_0000;
  let mut listeners = Vec::new();
  for line in bytes.split(|byte| *byte == b'\n') {
    let mut rest = line;
    let mut columns: Vec<&[u8]> = Vec::with_capacity(7);
    for _ in 0..7 {
      rest = rest.trim_ascii_start();
      let Some((token, after)) = split_first_token(rest) else {
        break;
      };
      columns.push(token);
      rest = after;
    }
    if columns.len() < 7 {
      continue;
    }
    let Some(flags) = std::str::from_utf8(columns[3])
      .ok()
      .and_then(|flags| u32::from_str_radix(flags, 16).ok())
    else {
      continue;
    };
    if flags & SS_ACCEPTCONN == 0 {
      continue;
    }
    let Some(name) = std::str::from_utf8(rest.trim_ascii_start()).ok() else {
      continue;
    };
    let (kind, path) = if let Some(path) = name.strip_prefix('@') {
      (EndpointKind::Abstract, path)
    } else {
      (EndpointKind::File, name)
    };
    if !path.starts_with('/') {
      continue;
    }
    let Some(inode) = std::str::from_utf8(columns[6])
      .ok()
      .and_then(|inode| inode.parse::<u64>().ok())
    else {
      continue;
    };
    listeners.push(Listening {
      inode,
      path: PathBuf::from(path),
      kind,
    });
  }
  listeners
}

fn split_first_token(bytes: &[u8]) -> Option<(&[u8], &[u8])> {
  if bytes.is_empty() {
    return None;
  }
  let end = bytes
    .iter()
    .position(u8::is_ascii_whitespace)
    .unwrap_or(bytes.len());
  Some((&bytes[..end], &bytes[end..]))
}

#[must_use]
pub fn listening() -> Vec<Listening> {
  #[cfg(target_os = "linux")]
  {
    std::fs::read("/proc/net/unix").map_or_else(|_| Vec::new(), |bytes| parse_proc_net_unix(&bytes))
  }
  #[cfg(not(target_os = "linux"))]
  {
    Vec::new()
  }
}

#[must_use]
pub fn listening_abstract(path: &Path) -> Option<Listening> {
  listening()
    .into_iter()
    .find(|listener| listener.kind == EndpointKind::Abstract && listener.path == path)
}

#[must_use]
pub fn is_socket_file(path: &Path) -> bool {
  use std::os::unix::fs::FileTypeExt;
  std::fs::symlink_metadata(path).is_ok_and(|meta| meta.file_type().is_socket())
}

#[must_use]
pub fn endpoint_exists(path: &Path) -> bool {
  let endpoint = super::transport::endpoint_behind(path);
  is_socket_file(&endpoint) || listening_abstract(&endpoint).is_some()
}

#[must_use]
pub fn is_endpoint_link(path: &Path) -> bool {
  !super::transport::is_addressable(path)
    && std::fs::symlink_metadata(path).is_ok_and(|meta| meta.file_type().is_symlink())
}

#[must_use]
pub fn endpoints_in(dir: &Path) -> Vec<PathBuf> {
  let mut endpoints: Vec<PathBuf> = listening()
    .into_iter()
    .filter(|listener| {
      listener.kind == EndpointKind::Abstract && listener.path.parent() == Some(dir)
    })
    .map(|listener| listener.path)
    .collect();
  if let Ok(entries) = std::fs::read_dir(dir) {
    endpoints.extend(
      entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| is_socket_file(path) || (is_endpoint_link(path) && endpoint_exists(path))),
    );
  }
  endpoints.sort();
  endpoints.dedup();
  endpoints
}

#[cfg(test)]
#[path = "endpoints_tests.rs"]
mod tests;
