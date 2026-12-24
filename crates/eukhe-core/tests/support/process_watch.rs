use std::time::{Duration, Instant};

pub fn process_alive(pid: i32) -> bool {
  let Ok(pid) = u32::try_from(pid) else {
    return false;
  };
  eukhe_types::platform::process::is_process_alive(pid).expect("the process liveness probe")
}

pub async fn await_process_gone(pid: i32) {
  let deadline = Instant::now() + Duration::from_mins(1);
  while process_alive(pid) {
    assert!(
      Instant::now() < deadline,
      "kernel pid {pid} outlived the drop of its owner (teardown gap)"
    );
    tokio::time::sleep(Duration::from_millis(50)).await;
  }
}
