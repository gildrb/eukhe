use super::*;

#[test]
fn the_core_decides_hosts_and_origins() {
  let allowed = vec!["box.ts.net".to_string()];
  assert_eq!(
    [
      host_allowed("127.0.0.1:8377", &[]),
      host_allowed("Box.ts.net", &allowed),
      host_allowed("evil.example", &allowed),
      same_origin("http://localhost", "localhost:80"),
      same_origin("https://evil.example", "127.0.0.1:8377"),
    ],
    [true, true, false, true, false]
  );
}
