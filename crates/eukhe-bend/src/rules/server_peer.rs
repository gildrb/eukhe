use eukhe_types::platform::access::{PeerRules, ServerVerdict};

use crate::wire::Writer;
use crate::Entry;

/// The rules of both ends of eukhe's sockets: the listener's peer rule
/// (`fsmode`) and the client's server rule.
pub const PEER_RULES: PeerRules = PeerRules {
  peer: crate::rules::fsmode::peer_verdict,
  server: server_verdict,
};

/// The verdict on the listener of an abstract endpoint of uid `uid` and
/// pid `pid`, for a client of `own_uid`, when `recorded` is the pid
/// recorded for the endpoint (0: none).
#[must_use]
pub fn server_verdict(uid: u32, own_uid: u32, pid: u32, recorded: u32) -> ServerVerdict {
  let mut request = Writer::new();
  request.u32(uid).u32(own_uid).u32(pid).u32(recorded);
  Entry::ServerPeer.evaluate(&mut request, |reader| {
    reader.choice(
      "a server verdict",
      &[
        ServerVerdict::Served,
        ServerVerdict::OtherUid,
        ServerVerdict::NoRecord,
        ServerVerdict::OtherPid,
      ],
    )
  })
}

#[cfg(test)]
#[path = "server_peer_tests.rs"]
mod tests;
