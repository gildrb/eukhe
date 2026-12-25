use super::*;

/// The ss text parse and the /proc parse agree on the same listeners,
/// a socket file and an abstract socket named by a path: same paths.
#[cfg(target_os = "linux")]
#[test]
fn proc_and_ss_parsers_agree_on_listeners() {
  let ss_lines = "u_str LISTEN 0      4096   /tmp/agent/daemon.sock 21049121            * 0    users:((\"eukhe\",pid=123,fd=14))\n\
u_str LISTEN 0      4096   @/home/u/.eukhe/run/daemon.sock 21049122            * 0    users:((\"eukhe\",pid=124,fd=14))\n";
  let ss = parse_ss_listeners(ss_lines, "eukhe");
  let proc_rows = eukhe_types::platform::endpoints::parse_proc_net_unix(
    b"Num RefCount Protocol Flags Type St Inode Path\n\
0000000047ecc27d: 00000002 00000000 00010000 0001 01  9703 /tmp/agent/daemon.sock\n\
0000000047ecc27e: 00000002 00000000 00010000 0001 01  9704 @/home/u/.eukhe/run/daemon.sock\n",
  );
  assert_eq!(
    ss.iter()
      .map(|daemon| (daemon.pid, daemon.socket_path.clone()))
      .collect::<Vec<_>>(),
    vec![
      (123, PathBuf::from("/tmp/agent/daemon.sock")),
      (124, PathBuf::from("/home/u/.eukhe/run/daemon.sock")),
    ]
  );
  assert_eq!(
    proc_rows
      .into_iter()
      .map(|row| row.path)
      .collect::<Vec<_>>(),
    vec![
      PathBuf::from("/tmp/agent/daemon.sock"),
      PathBuf::from("/home/u/.eukhe/run/daemon.sock"),
    ]
  );
}

#[test]
fn ss_parse_skips_foreign_process_names() {
  let sample =
    "u_str LISTEN 0      4096   /tmp/bus.sock 1 * 0    users:((\"dbus-daemon\",pid=7,fd=3))\n";
  assert!(parse_ss_listeners(sample, "eukhe").is_empty());
}
