use super::*;

fn strings(args: &[&str]) -> Vec<String> {
  args.iter().map(|arg| (*arg).to_string()).collect()
}

#[test]
fn arguments_parse_or_explain() {
  let args = strings(&[
    "--no-open",
    "--port",
    "8377",
    "--daemon-socket",
    "/tmp/d.sock",
    "--allow-host",
    "Box.Tail1234.ts.net",
    "--allow-host",
    "phone-proxy",
    "--rotate-token",
  ]);
  let parsed = parse_args(&args).unwrap();
  assert_eq!(
    (
      parsed.browser,
      parsed.port,
      parsed.daemon_socket,
      parsed.allowed_hosts,
      parsed.rotation
    ),
    (
      Browser::Skip,
      eukhe_dashboard::Port::Fixed(8377),
      Some("/tmp/d.sock"),
      vec!["box.tail1234.ts.net".to_string(), "phone-proxy".to_string()],
      eukhe_dashboard::Rotation::Rotate
    )
  );
  let parsed = parse_args(&[]).unwrap();
  assert_eq!(
    (
      parsed.browser,
      parsed.port,
      parsed.daemon_socket,
      parsed.allowed_hosts,
      parsed.rotation
    ),
    (
      Browser::Open,
      eukhe_dashboard::Port::Free,
      None,
      Vec::new(),
      eukhe_dashboard::Rotation::Keep
    )
  );
  let errors: Vec<String> = [
    strings(&["--port"]),
    strings(&["--port", "0"]),
    strings(&["--port", "http"]),
    strings(&["--open"]),
    strings(&["--allow-host"]),
    strings(&["--allow-host", "https://box.ts.net"]),
    strings(&["--allow-host", "box.ts.net:443"]),
  ]
  .iter()
  .map(|args| {
    parse_args(args)
      .err()
      .map_or_default(|error| error.to_string())
  })
  .collect();
  assert_eq!(
    errors,
    [
      "--port requires a value",
      "--port takes a port number (1-65535), not 0",
      "--port takes a port number (1-65535), not http",
      "unknown argument: --open",
      "--allow-host requires a value",
      "--allow-host takes a host name such as box.tail1234.ts.net, not https://box.ts.net",
      "--allow-host takes a host name such as box.tail1234.ts.net, not box.ts.net:443",
    ]
  );
}
