use eukhe_types::platform::access::{PeerRules, ServerVerdict};

use crate::wire::Writer;
use crate::Entry;

pub const PEER_RULES: PeerRules = PeerRules {
  peer: crate::rules::fsmode::peer_verdict,
  server: server_verdict,
};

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
mod tests {
  use super::*;

  #[test]
  fn the_server_rule_comes_from_the_compiled_core() {
    assert_eq!(
      [
        server_verdict(1000, 1000, 4242, 4242),
        server_verdict(1001, 1000, 4242, 4242),
        server_verdict(1001, 1000, 4242, 0),
        server_verdict(1000, 1000, 4242, 0),
        server_verdict(1000, 1000, 0, 0),
        server_verdict(1000, 1000, 4243, 4242),
      ],
      [
        ServerVerdict::Served,
        ServerVerdict::OtherUid,
        ServerVerdict::OtherUid,
        ServerVerdict::NoRecord,
        ServerVerdict::NoRecord,
        ServerVerdict::OtherPid,
      ]
    );
  }
}
