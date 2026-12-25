use super::*;

/// A synthetic default-scope state root inside a fixture directory:
/// unit tests never touch the ambient environment's real agent dir or
/// socket dir. Its socket dir is [`fixture_socket_dir`], its earlier
/// releases' socket dir [`fixture_legacy_socket_dir`].
fn fixture_root(dir: &Path) -> DaemonStateRoot {
  DaemonStateRoot {
    agent_dir: dir.join("agent"),
    default_socket_path: fixture_socket_dir(dir).join("daemon.sock"),
    scope: DiscoveryScope::Default {
      socket_dir: fixture_socket_dir(dir),
      legacy_socket_dir: fixture_legacy_socket_dir(dir),
    },
  }
}

/// The fixture's default socket dir.
fn fixture_socket_dir(dir: &Path) -> PathBuf {
  dir.join("sockets")
}

/// The fixture's socket dir of earlier releases, beside (not inside) its
/// agent dir like the product's `<tmp>/eukhe-<uid>` beside `~/.eukhe`.
fn fixture_legacy_socket_dir(dir: &Path) -> PathBuf {
  dir.join("legacy-sockets")
}

/// Accept-and-drop listener on `path`: a probe finds it reachable
/// without the hello wait (so it reads stale), and its socket file is a
/// live listener for the whole test.
fn listen(path: &Path) {
  let listener = std::os::unix::net::UnixListener::bind(path).expect("bind");
  std::thread::spawn(move || {
    for stream in listener.incoming() {
      drop(stream);
    }
  });
}

#[test]
fn worker_sockets_are_named_worker_sock_wherever_they_sit() {
  let dir = Path::new("/fixture/agent/sockets");
  assert!(is_worker_socket_path(&dir.join("worker-abc-123.sock")));
  assert!(is_worker_socket_path(Path::new(
    "/fixture/custom/worker-abc-123.sock"
  )));
  assert!(!is_worker_socket_path(&dir.join("daemon.sock")));
  assert!(!is_worker_socket_path(
    &dir.join("worker-abc-123.sock.lock")
  ));
}

#[test]
fn state_root_matches_scoped_paths_only() {
  let fixture = Path::new("/fixture");
  let default = fixture_root(fixture);
  let custom = PathBuf::from("/fixture/custom/daemon.sock");
  let candidates = [
    default.default_socket_path.clone(),
    fixture_socket_dir(fixture).join("other.sock"),
    fixture_legacy_socket_dir(fixture).join("daemon.sock"),
    default.agent_dir.join("nested/daemon.sock"),
    custom.clone(),
    PathBuf::from("/tmp/other-root/daemon.sock"),
  ];
  let socket_scoped = DaemonStateRoot {
    default_socket_path: custom,
    scope: DiscoveryScope::Socket,
    ..default.clone()
  };
  let agent_dir_scoped = DaemonStateRoot {
    scope: DiscoveryScope::AgentDir,
    ..default.clone()
  };
  let matches = |root: &DaemonStateRoot| -> Vec<bool> {
    candidates
      .iter()
      .map(|path| state_root_matches(root, path))
      .collect()
  };
  assert_eq!(
    [
      matches(&default),
      matches(&socket_scoped),
      matches(&agent_dir_scoped)
    ],
    [
      vec![true, true, true, true, false, false],
      vec![false, false, false, false, true, false],
      vec![false, false, false, true, false, false],
    ]
  );
}

#[test]
fn never_touch_paths_are_excluded_even_when_the_root_points_at_them() {
  for dir in NEVER_TOUCH_SOCKET_DIRS {
    let dir = Path::new(dir);
    let root = DaemonStateRoot {
      agent_dir: dir.to_path_buf(),
      default_socket_path: dir.join("daemon.sock"),
      scope: DiscoveryScope::Default {
        socket_dir: dir.to_path_buf(),
        legacy_socket_dir: dir.to_path_buf(),
      },
    };
    assert!(
      !state_root_matches(&root, &root.default_socket_path),
      "containment must beat root matching for {dir:?}"
    );
    assert!(!state_root_matches(&root, &dir.join("worker-x.sock")));
  }
  assert!(is_never_touch(Path::new("/tmp/mission-daemon")));
  assert!(is_never_touch(Path::new("/tmp/mission-daemon/daemon.sock")));
  assert!(is_never_touch(Path::new("/tmp/eukhe-1000")));
  assert!(!is_never_touch(Path::new("/tmp")));
  assert!(!is_never_touch(Path::new("/tmp/other/daemon.sock")));
}

#[test]
fn a_scan_rooted_on_a_never_touch_dir_surfaces_no_listeners() {
  for dir in NEVER_TOUCH_SOCKET_DIRS {
    let dir = *dir;
    let root = DaemonStateRoot {
      agent_dir: PathBuf::from(dir),
      default_socket_path: PathBuf::from(dir).join("daemon.sock"),
      scope: DiscoveryScope::Default {
        socket_dir: PathBuf::from(dir),
        legacy_socket_dir: PathBuf::from(dir),
      },
    };
    assert!(
      scan_listening_daemons(&root).is_empty(),
      "scan rooted at {dir} must not surface listeners"
    );
  }
}

#[test]
fn a_probe_never_connects_to_a_never_touch_path() {
  let probe = probe_daemon(Path::new("/tmp/mission-daemon/daemon.sock"));
  assert!(!probe.reachable);
}

#[test]
fn discovery_reports_orphan_files_inside_the_given_root_only() {
  let tmp = tempfile::tempdir().expect("tempdir");
  let root = fixture_root(tmp.path());
  let socket_dir = fixture_socket_dir(tmp.path());
  std::fs::create_dir_all(&socket_dir).expect("socket dir");
  // Bind and drop: the listener's socket file stays behind (std does
  // not unlink it), an orphan file in the fixture root.
  drop(std::os::unix::net::UnixListener::bind(socket_dir.join("leftover.sock")).expect("bind"));
  let infos = discover_daemons(&root);
  assert_eq!(infos.len(), 1);
  assert_eq!(infos[0].socket_path, socket_dir.join("leftover.sock"));
  assert_eq!(infos[0].status, DaemonStatus::OrphanFile);
  // Not the root's default path: leftover.sock, not daemon.sock.
  assert!(!infos[0].is_default);
}

/// The default scope finds this release's endpoint in the socket dir
/// (on Linux an abstract socket: no file) and an earlier release's
/// daemon still listening on a socket file in the legacy dir.
#[test]
fn the_default_scope_finds_the_endpoint_and_the_earlier_releases_daemon() {
  let tmp = tempfile::tempdir().expect("tempdir");
  let root = fixture_root(tmp.path());
  for dir in [
    fixture_socket_dir(tmp.path()),
    fixture_legacy_socket_dir(tmp.path()),
  ] {
    std::fs::create_dir_all(dir).expect("socket dir");
  }
  let legacy = fixture_legacy_socket_dir(tmp.path()).join("daemon.sock");
  let listener =
    eukhe_types::platform::transport::bind_std(&root.default_socket_path).expect("bind");
  std::thread::spawn(move || {
    for stream in listener.incoming() {
      drop(stream);
    }
  });
  listen(&legacy);
  let mut found: Vec<PathBuf> = discover_daemons(&root)
    .into_iter()
    .map(|info| info.socket_path)
    .collect();
  found.sort();
  assert_eq!(found, vec![legacy, root.default_socket_path]);
}

/// The invocation's scope follows what it names: a socket (flag, then
/// env) scopes it to that socket whatever else is set, an agent dir to
/// that agent dir, and only an invocation naming neither gets the
/// default scope with the per-user socket dir.
#[test]
fn the_invocation_scope_follows_the_named_socket_then_agent_dir() {
  let tmp = tempfile::tempdir().expect("tempdir");
  let socket = tmp.path().join("env-daemon.sock");
  let agent_dir = tmp.path().join("agent");
  let scopes = {
    let _env = config::env_lock();
    let saved: Vec<(&str, Option<std::ffi::OsString>)> = [
      eukhe_client::paths::ENV_DAEMON_SOCKET,
      config::ENV_AGENT_DIR,
    ]
    .into_iter()
    .map(|key| (key, std::env::var_os(key)))
    .collect();
    std::env::remove_var(eukhe_client::paths::ENV_DAEMON_SOCKET);
    std::env::remove_var(config::ENV_AGENT_DIR);
    let unscoped = current_state_root(None).scope;
    let flag = current_state_root(socket.to_str()).scope;
    std::env::set_var(config::ENV_AGENT_DIR, &agent_dir);
    let agent_dir_env = current_state_root(None).scope;
    std::env::set_var(eukhe_client::paths::ENV_DAEMON_SOCKET, &socket);
    let both_env = current_state_root(None).scope;
    for (key, value) in saved {
      if let Some(value) = value {
        std::env::set_var(key, value);
      } else {
        std::env::remove_var(key);
      }
    }
    [unscoped, flag, agent_dir_env, both_env]
  };
  assert_eq!(
    scopes,
    [
      DiscoveryScope::Default {
        socket_dir: eukhe_types::platform::daemon_socket::socket_dir(),
        legacy_socket_dir: eukhe_types::platform::daemon_socket::legacy_socket_dir(),
      },
      DiscoveryScope::Socket,
      DiscoveryScope::AgentDir,
      DiscoveryScope::Socket,
    ]
  );
}

/// The regression: an invocation scoped to its own socket or agent dir
/// also swept the per-user default socket dir, so an isolated
/// `shutdown --force` stopped the user's default daemon. Live
/// listeners on the default socket and on a custom socket: the socket
/// scope finds its own only, the agent-dir scope neither (a daemon
/// inside the agent dir is found by the listener census, which these
/// non-product listeners are not part of), and the default scope never
/// the custom socket it was not given.
#[test]
fn each_scope_discovers_its_own_daemons_only() {
  let tmp = tempfile::tempdir().expect("tempdir");
  let default = fixture_root(tmp.path());
  std::fs::create_dir_all(fixture_socket_dir(tmp.path())).expect("socket dir");
  let custom = tmp.path().join("custom-daemon.sock");
  for socket in [&default.default_socket_path, &custom] {
    listen(socket);
  }
  let socket_scoped = DaemonStateRoot {
    default_socket_path: custom.clone(),
    scope: DiscoveryScope::Socket,
    ..default.clone()
  };
  let agent_dir_scoped = DaemonStateRoot {
    scope: DiscoveryScope::AgentDir,
    ..default.clone()
  };
  let found = |root: &DaemonStateRoot| -> Vec<PathBuf> {
    discover_daemons(root)
      .into_iter()
      .map(|info| info.socket_path)
      .collect()
  };
  assert_eq!(
    [
      found(&socket_scoped),
      found(&agent_dir_scoped),
      found(&default)
    ],
    [
      vec![custom],
      Vec::new(),
      vec![default.default_socket_path.clone()],
    ]
  );
}

/// The regression: a daemon started on `EUKHE_DAEMON_SOCKET` (or
/// `--daemon-socket`) outside the socket dir and the agent dir was out
/// of the invocation's root, so `shutdown --force` reported "No
/// background services found." while it ran. The invocation's socket
/// (flag, then env) is its root's own socket, and discovery finds a
/// daemon there wherever it sits.
#[test]
fn the_invocations_daemon_socket_is_discovered_outside_the_socket_dir() {
  let tmp = tempfile::tempdir().expect("tempdir");
  let env_socket = tmp.path().join("env-daemon.sock");
  let flag_socket = tmp.path().join("flag-daemon.sock");
  let (from_env, from_flag) = {
    let _env = config::env_lock();
    let saved = std::env::var_os(eukhe_client::paths::ENV_DAEMON_SOCKET);
    std::env::set_var(eukhe_client::paths::ENV_DAEMON_SOCKET, &env_socket);
    let roots = (
      current_state_root(None),
      current_state_root(flag_socket.to_str()),
    );
    if let Some(value) = saved {
      std::env::set_var(eukhe_client::paths::ENV_DAEMON_SOCKET, value);
    } else {
      std::env::remove_var(eukhe_client::paths::ENV_DAEMON_SOCKET);
    }
    roots
  };
  assert_eq!(from_env.default_socket_path, env_socket);
  assert_eq!(from_flag.default_socket_path, flag_socket);

  // Accepted connections drop at once: the probe is reachable
  // without the hello wait.
  listen(&env_socket);
  let root = DaemonStateRoot {
    agent_dir: tmp.path().join("agent"),
    default_socket_path: env_socket.clone(),
    scope: DiscoveryScope::Socket,
  };
  let found: Vec<(PathBuf, bool, DaemonStatus)> = discover_daemons(&root)
    .into_iter()
    .map(|info| (info.socket_path, info.is_default, info.status))
    .collect();
  assert_eq!(found, vec![(env_socket, true, DaemonStatus::Stale)]);
}

/// The regression: a daemon left running by an older build of the same
/// version (its `runtime.buildId` the bare version, or another commit)
/// read as current, so the client kept using the old engine. Only this
/// build's identity, or a hello without one, is current.
#[test]
fn a_same_version_daemon_of_another_build_is_stale() {
  let probe = |build_id: Option<String>| ProbeResult {
    version: Some(config::version().to_string()),
    protocol_version: Some(eukhe_types::daemon::DAEMON_PROTOCOL_VERSION),
    protocol_name: Some(eukhe_types::daemon::DAEMON_PROTOCOL_NAME.to_string()),
    schema_id: Some(eukhe_types::daemon::DAEMON_SCHEMA_ID.to_string()),
    build_id,
    reachable: true,
    ..ProbeResult::default()
  };
  let statuses: Vec<DaemonStatus> = [
    Some(eukhe_build_info::DAEMON_BUILD_ID.to_string()),
    Some(format!("eukhe-daemon-rs-{}+d1ca7bf22000", config::VERSION)),
    Some(format!("{}.dirty", eukhe_build_info::DAEMON_BUILD_ID)),
    None,
  ]
  .into_iter()
  .map(|build_id| classify_reachable(&probe(build_id)))
  .collect();
  assert_eq!(
    statuses,
    vec![
      DaemonStatus::Current,
      DaemonStatus::Stale,
      DaemonStatus::Stale,
      DaemonStatus::Current,
    ]
  );
}

#[test]
fn quiet_period_completes_after_the_threshold() {
  assert!(evaluate_shutdown_quiet_period(1_500, Some(500)));
  assert!(!evaluate_shutdown_quiet_period(1_200, Some(500)));
  assert!(!evaluate_shutdown_quiet_period(2_000, None));
}
