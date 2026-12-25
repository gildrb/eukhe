use std::path::{Path, PathBuf};

/// How a listening endpoint is named.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EndpointKind {
  /// A Linux abstract socket whose name is the path's bytes.
  Abstract,
  /// A socket file at the path.
  File,
}

/// One listening Unix socket of the kernel's census.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Listening {
  /// The socket's inode (sockfs), the key `/proc/<pid>/fd` links name.
  pub inode: u64,
  /// The endpoint's path: the file's path, or the path an abstract name
  /// spells.
  pub path: PathBuf,
  pub kind: EndpointKind,
}

/// Parse `/proc/net/unix` rows into the *listening* sockets whose name is
/// an absolute path, as a file or an abstract name (`@/...`). Columns:
/// `Num RefCount Protocol Flags Type St Inode Path`; a listener carries
/// `__SO_ACCEPTCON` (0x10000) in Flags. The path is the remainder of the
/// line after the seventh column, so a path with spaces stays whole; a
/// row whose path is not UTF-8 is skipped, the rest of the census kept.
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

/// The kernel's census of listening Unix sockets with path names (Linux;
/// empty elsewhere, and when `/proc/net/unix` cannot be read).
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

/// The listening abstract socket named by `path`, if one listens (Linux).
#[must_use]
pub fn listening_abstract(path: &Path) -> Option<Listening> {
  listening()
    .into_iter()
    .find(|listener| listener.kind == EndpointKind::Abstract && listener.path == path)
}

/// Whether a socket file is at `path` (not following a link).
#[must_use]
pub fn is_socket_file(path: &Path) -> bool {
  use std::os::unix::fs::FileTypeExt;
  std::fs::symlink_metadata(path).is_ok_and(|meta| meta.file_type().is_socket())
}

/// Whether an endpoint is at `path` ([`super::transport::endpoint_behind`]:
/// through a link at a path too long to name one): a listening abstract
/// socket named by it, or a socket file there (live or left by a crashed
/// listener).
#[must_use]
pub fn endpoint_exists(path: &Path) -> bool {
  let endpoint = super::transport::endpoint_behind(path);
  is_socket_file(&endpoint) || listening_abstract(&endpoint).is_some()
}

/// Whether `path` is too long to name an endpoint and is a symbolic link:
/// the link to the short endpoint eukhe bound for it.
#[must_use]
pub fn is_endpoint_link(path: &Path) -> bool {
  !super::transport::is_addressable(path)
    && std::fs::symlink_metadata(path).is_ok_and(|meta| meta.file_type().is_symlink())
}

/// The endpoints directly in `dir`: socket files there, links there to an
/// endpoint ([`is_endpoint_link`]), and listening abstract sockets whose
/// path's parent is `dir`. Sorted, without duplicates.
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
