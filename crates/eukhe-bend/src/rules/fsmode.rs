use eukhe_types::platform::access::PeerVerdict;

use crate::wire::{Reader, WireError, Writer};
use crate::{Entry, Error};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Node {
  Missing,
  Dir,
  Link,
  Other,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Why {
  Link,
  NotDir,
  Owner,
  Mode,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DirVerdict {
  Create(u32),
  Use,
  Refuse(Why),
}

#[must_use]
pub fn socket_dir(node: Node, owner_uid: u32, own_uid: u32, mode: u32) -> DirVerdict {
  let mut request = Writer::new();
  request
    .tag(0)
    .tag(node as u32)
    .u32(owner_uid)
    .u32(own_uid)
    .u32(mode);
  Entry::Fsmode.evaluate(&mut request, |reader| {
    Ok(match reader.tag_of(3, "a socket dir verdict")? {
      0 => DirVerdict::Create(mode_of(reader)?),
      1 => DirVerdict::Use,
      _ => DirVerdict::Refuse(reader.choice(
        "why a socket dir is refused",
        &[Why::Link, Why::NotDir, Why::Owner, Why::Mode],
      )?),
    })
  })
}

fn mode_of(reader: &mut Reader<'_>) -> Result<u32, WireError> {
  let mut mode = 0;
  for _ in 0..3 {
    mode = mode * 8 + reader.tag_of(8, "an octal digit of a mode")?;
  }
  Ok(mode)
}

#[must_use]
pub fn peer_verdict(peer_uid: u32, own_uid: u32) -> PeerVerdict {
  let mut request = Writer::new();
  request.tag(1).u32(peer_uid).u32(own_uid);
  Entry::Fsmode.evaluate(&mut request, |reader| {
    Ok(if reader.bool()? {
      PeerVerdict::Accept
    } else {
      PeerVerdict::Drop
    })
  })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Made {
  Dir,
  File,
}

#[must_use]
pub fn made_mode(made: Made) -> u32 {
  let mut request = Writer::new();
  request.tag(2).tag(made as u32);
  Entry::Fsmode.evaluate(&mut request, mode_of)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stat {
  Absent,
  File,
  Dir,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cwd {
  Opened,
  NeedsCwd,
  Gone,
  NotDir,
}

/// # Errors
pub fn session_cwd(cwd: Option<&str>, stat: Stat) -> Result<Cwd, Error> {
  let mut request = Writer::new();
  request.tag(3);
  request.optional(cwd, Writer::str);
  request.tag(stat as u32);
  Entry::Fsmode.query(&mut request, |reader| {
    reader.choice(
      "a working dir verdict",
      &[Cwd::Opened, Cwd::NeedsCwd, Cwd::Gone, Cwd::NotDir],
    )
  })
}

#[cfg(test)]
mod tests {
  use eukhe_types::platform::access::{PRIVATE_DIR_MODE, PRIVATE_FILE_MODE};

  use super::*;

  #[test]
  fn the_local_access_decisions_come_from_the_compiled_core() {
    assert_eq!(
      (
        socket_dir(Node::Missing, 0, 1000, 0),
        socket_dir(Node::Dir, 1000, 1000, 0o755),
        socket_dir(Node::Dir, 1000, 1000, 0o720),
        peer_verdict(1000, 0),
        made_mode(Made::Dir),
        made_mode(Made::File),
        session_cwd(Some(""), Stat::Absent).expect("a short path"),
      ),
      (
        DirVerdict::Create(0o700),
        DirVerdict::Use,
        DirVerdict::Refuse(Why::Mode),
        PeerVerdict::Drop,
        PRIVATE_DIR_MODE,
        PRIVATE_FILE_MODE,
        Cwd::NeedsCwd,
      )
    );
  }
}
