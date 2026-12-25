use super::*;

fn owner(argv: &[&str], same_user: bool) -> SocketOwner {
  SocketOwner {
    // No live process: the executable lookup answers None, so the
    // family check runs on argv0.
    pid: u32::MAX,
    argv: argv.iter().map(|arg| (*arg).to_string()).collect(),
    same_user,
    start_id: None,
  }
}

#[test]
fn only_a_same_user_family_supervisor_on_this_socket_may_be_stopped() {
  let socket = Path::new("/run/test/daemon.sock");
  let cases: [(&[&str], bool, Option<&str>); 8] = [
    (
      &[
        "/nix/store/x/libexec/eukhe/eukhe-old",
        "--mode",
        "daemon",
        "--daemon-socket",
        "/run/test/daemon.sock",
      ],
      true,
      None,
    ),
    (
      &[
        "/opt/eukhe",
        "--mode=daemon",
        "--daemon-socket=/run/test/daemon.sock",
      ],
      true,
      None,
    ),
    (
      &[
        "/opt/eukhe",
        "--mode",
        "daemon",
        "--daemon-socket",
        "/run/test/daemon.sock",
      ],
      false,
      Some("it belongs to another user"),
    ),
    (
      &[
        "/usr/bin/python3",
        "--mode",
        "daemon",
        "--daemon-socket",
        "/run/test/daemon.sock",
      ],
      true,
      Some("it is not an eukhe executable"),
    ),
    (
      &[
        "/opt/eukhed",
        "--mode",
        "daemon",
        "--daemon-socket",
        "/run/test/daemon.sock",
      ],
      true,
      Some("it is not an eukhe executable"),
    ),
    (
      &[
        "/opt/eukhe",
        "--mode",
        "rpc",
        "--daemon-socket",
        "/run/test/daemon.sock",
      ],
      true,
      Some("it is not running in --mode daemon"),
    ),
    (
      &[
        "/opt/eukhe",
        "--mode",
        "daemon",
        "--daemon-socket",
        "/run/other.sock",
      ],
      true,
      Some("its command line does not name --daemon-socket /run/test/daemon.sock"),
    ),
    // No socket flag: only the default socket is this daemon's.
    (
      &["/opt/eukhe", "--mode", "daemon"],
      true,
      Some("its command line does not name --daemon-socket /run/test/daemon.sock"),
    ),
  ];
  for (argv, same_user, expected) in cases {
    assert_eq!(
      owner(argv, same_user).refusal(socket).as_deref(),
      expected,
      "{argv:?}"
    );
  }
}
