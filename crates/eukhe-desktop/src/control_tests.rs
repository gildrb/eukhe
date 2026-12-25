use super::*;

fn lock_path(name: &str) -> PathBuf {
  std::env::temp_dir().join(format!("eukhe-desktop-{name}-{}.lock", std::process::id()))
}

#[test]
fn a_second_session_finds_the_lease_taken_and_named() {
  let path = lock_path("lease");
  let source = CancelSource::default();
  let first = InputLease::acquire(&path, "agent-a", &source.token());
  assert!(first.is_ok());
  let file = open_lock(&path).unwrap_or_else(|error| panic!("{error}"));
  assert!(matches!(file.try_lock(), Err(TryLockError::WouldBlock)));
  assert_eq!(
    holder_of(&file),
    Holder::Named {
      name: "agent-a".to_owned(),
      pid: std::process::id()
    }
  );
  drop(first);
  assert!(InputLease::acquire(&path, "agent-b", &source.token()).is_ok());
  assert!(std::fs::remove_file(&path).is_ok());
}

#[test]
fn a_cancel_ends_waits_and_marks_sent_input_unverified() {
  let source = CancelSource::default();
  let token = source.token();
  source.cancel();
  assert_eq!(
    token.wait(Duration::from_secs(60)),
    Err(Error::Refused(Refusal::Cancelled))
  );
  assert_eq!(
    token.check_sent(Sent::Some),
    Err(Error::Unverified(Unverified::Interrupted(
      Interruption::Cancelled
    )))
  );
  source.emergency_stop().escape();
  assert_eq!(
    token.check_sent(Sent::Some),
    Err(Error::Unverified(Unverified::Interrupted(
      Interruption::Escape
    )))
  );
  assert_eq!(source.token().check_sent(Sent::Nothing), Ok(()));
}
