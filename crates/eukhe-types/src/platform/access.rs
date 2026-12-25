pub const PRIVATE_FILE_MODE: u32 = 0o600;
pub const PRIVATE_DIR_MODE: u32 = 0o700;

#[must_use]
pub fn current_uid() -> u32 {
  nix::unistd::getuid().as_raw()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PeerVerdict {
  Accept,
  Drop,
}

pub type PeerRule = fn(u32, u32) -> PeerVerdict;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ServerVerdict {
  Served,
  OtherUid,
  NoRecord,
  OtherPid,
}

pub type ServerRule = fn(u32, u32, u32, u32) -> ServerVerdict;

#[derive(Clone, Copy, Debug)]
pub struct PeerRules {
  pub peer: PeerRule,
  pub server: ServerRule,
}
