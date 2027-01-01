use super::*;

#[test]
fn the_opener_page_is_private_and_redirects() {
  let dir = tempfile::tempdir().expect("tempdir");
  let path = dir.path().join("dashboard-open.html");
  opener_page(&path, "http://127.0.0.1:8377/#token=ab").expect("written");
  assert_eq!(
            (
                std::fs::metadata(&path).expect("metadata").permissions().mode() & 0o777,
                std::fs::read_to_string(&path).expect("read"),
            ),
            (
                0o600,
                "<!doctype html>\n<meta charset=\"utf-8\">\n<meta name=\"referrer\" content=\"no-referrer\">\n<meta http-equiv=\"refresh\" content=\"0;url=http://127.0.0.1:8377/#token=ab\">\n<title>eukhe dashboard</title>\n<a href=\"http://127.0.0.1:8377/#token=ab\">Open the eukhe dashboard</a>\n".to_string()
            )
        );
}

#[test]
fn a_token_is_kept_private_until_rotated() {
  let dir = tempfile::tempdir().expect("tempdir");
  let path = dir.path().join("agent").join("dashboard-token");
  let first = pairing_token(&path, Rotation::Keep).expect("made");
  let mode = |path: &Path| {
    std::fs::metadata(path)
      .expect("metadata")
      .permissions()
      .mode()
      & 0o777
  };
  std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).expect("chmod");
  let kept = pairing_token(&path, Rotation::Keep).expect("kept");
  let kept_mode = mode(&path);
  let rotated = pairing_token(&path, Rotation::Rotate).expect("rotated");
  let stored = std::fs::read_to_string(&path).expect("stored");
  let leftovers: Vec<_> = std::fs::read_dir(path.parent().expect("folder"))
    .expect("list")
    .map(|entry| entry.expect("entry").file_name())
    .collect();
  assert_eq!(
    (
      kept == first,
      kept_mode,
      rotated == first,
      mode(&path),
      stored,
      leftovers,
      format!("{rotated:?}"),
    ),
    (
      true,
      0o600,
      false,
      0o600,
      format!("{}\n", rotated.secret_hex()),
      vec![std::ffi::OsString::from("dashboard-token")],
      "PairingToken(..)".to_string(),
    )
  );
}

#[test]
fn a_damaged_file_is_an_error_without_its_text() {
  let dir = tempfile::tempdir().expect("tempdir");
  let path = dir.path().join("dashboard-token");
  std::fs::write(&path, "secret-but-not-a-token\n").expect("write");
  let error = format!(
    "{:#}",
    pairing_token(&path, Rotation::Keep).expect_err("damaged")
  );
  assert!(error.contains(path.to_string_lossy().as_ref()));
  assert!(!error.contains("secret-but-not-a-token"));
}

/// Each socket's gate pairs only on the file's token and ends at the
/// first frame after a rotation; nothing runs after a refusal (laws
/// `dash_conn_*` pin every verdict).
#[tokio::test]
async fn a_socket_runs_only_while_its_token_is_the_files() {
  let dir = tempfile::tempdir().expect("tempdir");
  let path = dir.path().join("dashboard-token");
  let mut unset = Gate::open();
  let none = unset.first(
    &First::Pair(PairingToken([1; TOKEN_BYTES]).secret_hex()),
    &Disk::read(&path).await,
  );
  let first = pairing_token(&path, Rotation::Keep).expect("made");
  let mut tab = Gate::open();
  let mut run = vec![tab.first(&First::Pair(first.secret_hex()), &Disk::read(&path).await)];
  run.push(tab.frame(&Disk::read(&path).await));
  let second = pairing_token(&path, Rotation::Rotate).expect("rotated");
  run.push(tab.frame(&Disk::read(&path).await));
  run.push(tab.frame(&Disk::read(&path).await));
  let mut old = Gate::open();
  let mut junk = Gate::open();
  let mut fresh = Gate::open();
  let stale = old.first(&First::Pair(first.secret_hex()), &Disk::read(&path).await);
  let malformed = junk.first(&First::Pair("x".to_owned()), &Disk::read(&path).await);
  assert!(matches!(none, Verdict::Refuse(_)));
  assert!(matches!(stale, Verdict::Refuse(_)));
  assert_ne!(none, stale);
  assert_eq!(malformed, stale);
  assert_eq!(run, [Verdict::Paired, Verdict::Run, stale, Verdict::Closed]);
  assert_eq!(junk.frame(&Disk::read(&path).await), Verdict::Closed);
  assert_eq!(
    fresh.first(
      &First::Pair(second.secret_hex().to_uppercase()),
      &Disk::read(&path).await
    ),
    Verdict::Paired
  );
  assert_eq!(fresh.frame(&Disk::read(&path).await), Verdict::Run);
}
