use super::*;

#[tokio::test]
async fn wait_for_exit_resolves_at_once_for_a_reaped_pid() {
  let mut child = std::process::Command::new("sleep")
    .arg("600")
    .spawn()
    .expect("spawn sleep");
  let pid = child.id();
  child.kill().expect("kill sleep");
  child.wait().expect("reap sleep");
  assert!(
    wait_for_exit(pid).await.is_ok(),
    "a reaped pid resolves at once"
  );
}
