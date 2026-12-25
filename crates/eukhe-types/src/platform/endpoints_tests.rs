use super::*;

/// The row shapes of `/proc/net/unix`: a listening file socket, a
/// listening abstract socket named by a path, a connected socket (no
/// path), a bound socket that does not listen, an abstract name that is
/// no path, and a path with a space.
#[test]
fn the_census_keeps_listeners_named_by_paths() {
  let sample = b"Num       RefCount Protocol Flags    Type St Inode Path\n\
0000000047ecc27d: 00000002 00000000 00010000 0001 01  9703 /tmp/agent/daemon.sock\n\
0000000047ecc27e: 00000002 00000000 00010000 0001 01  9704 @/home/u/.eukhe/run/daemon.sock\n\
0000000000ac5346: 00000003 00000000 00000000 0001 03  9700\n\
0000000047ecc280: 00000002 00000000 00000000 0001 01  9710 /tmp/agent/bound.sock\n\
0000000047ecc281: 00000002 00000000 00010000 0001 01  9711 @xdg-portal\n\
0000000047ecc282: 00000002 00000000 00010000 0001 01  9712 /tmp/agent sandbox/daemon.sock\n";
  assert_eq!(
    parse_proc_net_unix(sample),
    vec![
      Listening {
        inode: 9703,
        path: PathBuf::from("/tmp/agent/daemon.sock"),
        kind: EndpointKind::File,
      },
      Listening {
        inode: 9704,
        path: PathBuf::from("/home/u/.eukhe/run/daemon.sock"),
        kind: EndpointKind::Abstract,
      },
      Listening {
        inode: 9712,
        path: PathBuf::from("/tmp/agent sandbox/daemon.sock"),
        kind: EndpointKind::File,
      },
    ]
  );
}

/// A non-UTF-8 row is skipped; the rows after it are kept.
#[test]
fn a_non_utf8_row_keeps_the_rest() {
  let mut sample = b"0000000047ecc27d: 00000002 00000000 00010000 0001 01  9703 /tmp/".to_vec();
  sample.extend_from_slice(b"\xff/daemon.sock\n");
  sample.extend_from_slice(
    b"0000000047ecc27e: 00000002 00000000 00010000 0001 01  9704 @/tmp/a.sock\n",
  );
  assert_eq!(
    parse_proc_net_unix(&sample),
    vec![Listening {
      inode: 9704,
      path: PathBuf::from("/tmp/a.sock"),
      kind: EndpointKind::Abstract,
    }]
  );
}

/// A bound endpoint is found in its dir and by its path; after it
/// closes it is gone (Linux: no file is left).
#[tokio::test]
async fn a_bound_endpoint_is_found_until_it_closes() {
  let dir = tempfile::TempDir::new().expect("temp dir");
  let socket = dir.path().join("daemon.sock");
  let listener = crate::platform::transport::bind_tokio(&socket).expect("bind");
  assert_eq!(
    (endpoint_exists(&socket), endpoints_in(dir.path())),
    (true, vec![socket.clone()])
  );
  drop(listener);
  #[cfg(target_os = "linux")]
  assert_eq!(
    (endpoint_exists(&socket), endpoints_in(dir.path())),
    (false, Vec::<PathBuf>::new())
  );
}
