use super::*;

fn build<'a>(version: &'a str, id: &'a str) -> Build<'a> {
  Build { version, id }
}

/// A version longer than the wire's longest string reaches the core
/// cut to its head: it has no rank, so an interactive start of a
/// release replaces it, and no call fails.
#[test]
fn a_huge_version_has_no_rank() {
  let huge = format!("0.1.0-{}", "x".repeat(eukhe_bend::wire::STR_MAX));
  let daemon = build(&huge, "eukhe-daemon-rs-huge");
  let client = build("0.0.1", "eukhe-daemon-rs-0.0.1");
  assert_eq!(
    (
      replacement_verdict(client, daemon, Caller::Interactive),
      relation(daemon, client)
    ),
    (Replacement::Replace, Relation::Newer)
  );
}

/// Another build of the same version is not replaced; the client tells
/// the user which build runs.
#[test]
fn another_build_of_the_same_version_is_kept_and_named() {
  let client = build("0.10.0-dev", "eukhe-daemon-rs-0.10.0-dev+aaaaaaaaaaaa");
  let daemon = build("0.10.0-dev", "eukhe-daemon-rs-0.10.0-dev+bbbbbbbbbbbb");
  assert_eq!(
    replacement_verdict(client, daemon, Caller::Interactive),
    Replacement::Keep(Relation::Other)
  );
  let notice = kept_daemon_notice(client, daemon).expect("a different build needs a notice");
  assert!(notice.contains("0.10.0-dev+bbbbbbbbbbbb"));
}
