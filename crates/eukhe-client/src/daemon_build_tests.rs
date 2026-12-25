use super::*;

fn build<'a>(version: &'a str, id: &'a str) -> Build<'a> {
  Build { version, id }
}

/// A client older than the daemon tells the user so, through the real
/// core call.
#[test]
fn an_older_client_names_the_newer_daemon() {
  let old = build("0.9.9-main.46", "eukhe-daemon-rs-0.9.9-main.46");
  let new = build("0.10.40", "eukhe-daemon-rs-0.10.40+0123456789ab");
  assert_eq!(
            kept_daemon_notice(old, new),
            Some(
                "this eukhe (v0.9.9-main.46) is older than the running daemon (v0.10.40): update or run `eukhe shutdown`"
                    .to_string()
            )
        );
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
            (
                replacement_verdict(client, daemon, Caller::Interactive),
                kept_daemon_notice(client, daemon)
            ),
            (
                Replacement::Keep(Relation::Other),
                Some(
                    "The background service runs another build of eukhe 0.10.0-dev (0.10.0-dev+bbbbbbbbbbbb); it does not restart automatically (run: eukhe shutdown)."
                        .to_string()
                )
            )
        );
}
