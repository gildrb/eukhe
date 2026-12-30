use super::*;
use crate::preferences::theme::ColorMode;
use std::time::{Duration, Instant};

fn theme() -> Theme {
  Theme::builtin("forge", ColorMode::TrueColor)
}

async fn wait_for(pane: &mut TtyPane, mut ready: impl FnMut(&TtyPane) -> bool) {
  let wake = pane.wake();
  let deadline = Instant::now() + Duration::from_secs(5);
  loop {
    pane.drain();
    if ready(pane) {
      return;
    }
    let left = deadline.saturating_duration_since(Instant::now());
    assert!(!left.is_zero(), "pty pane did not reach the expected state");
    let _ = tokio::time::timeout(left, wake.notified()).await;
  }
}

fn line_text(line: &Line) -> String {
  line.iter().map(|span| span.content.as_str()).collect()
}

#[tokio::test]
async fn pane_shows_output_and_exits() {
  let dir = tempfile::tempdir().expect("tempdir");
  let mut pane = TtyPane::spawn("echo tty-ok", dir.path(), 40, 4).expect("spawn pty pane");
  wait_for(&mut pane, |pane| pane.status != TtyStatus::Running).await;
  assert_eq!(pane.status, TtyStatus::Exited(Some(0)));
  let rows = pane.render(&theme(), 40, 4, "hint");
  assert_eq!(rows.len(), 4);
  assert!(line_text(&rows[0]).contains("echo tty-ok"));
  assert!(line_text(&rows[0]).contains("exited 0"));
  assert!(rows.iter().any(|row| line_text(row).contains("tty-ok")));
}

#[tokio::test]
async fn input_reaches_child_and_resize_updates_terminal() {
  let dir = tempfile::tempdir().expect("tempdir");
  let mut pane = TtyPane::spawn("head -n 1", dir.path(), 30, 4).expect("spawn pty pane");
  pane.write_bytes(b"hello-terminal\r");
  wait_for(&mut pane, |pane| pane.status != TtyStatus::Running).await;
  assert_eq!(pane.status, TtyStatus::Exited(Some(0)));
  let rows = pane.render(&theme(), 50, 5, "hint");
  assert!(rows
    .iter()
    .any(|row| line_text(row).contains("hello-terminal")));
  assert_eq!(pane.size, (50, 4));
}

#[tokio::test]
async fn resize_reaches_the_child_winsize() {
  let dir = tempfile::tempdir().expect("tempdir");
  let mut pane = TtyPane::spawn("read line; stty size", dir.path(), 30, 4).expect("spawn pty pane");
  pane.resize(50, 6);
  pane.write_bytes(b"\r");
  wait_for(&mut pane, |pane| pane.status != TtyStatus::Running).await;
  assert_eq!(pane.status, TtyStatus::Exited(Some(0)));
  let rows = pane.render(&theme(), 50, 7, "hint");
  assert!(
    rows.iter().any(|row| line_text(row).contains("6 50")),
    "child saw no resized winsize: {rows:?}"
  );
}

#[tokio::test]
async fn force_kill_stops_the_process_group() {
  let dir = tempfile::tempdir().expect("tempdir");
  let mut pane = TtyPane::spawn(
    "exec /bin/sh -c 'sleep 30 & echo $! > child.pid; echo READY; wait'",
    dir.path(),
    40,
    4,
  )
  .expect("spawn pty pane");
  wait_for(&mut pane, |pane| {
    pane.vt.rows_len() > 0
      && (0..pane.vt.rows_len()).any(|row| {
        pane
          .vt
          .row_at(row)
          .is_some_and(|row| row.text().contains("READY"))
      })
  })
  .await;
  let pid_path = dir.path().join("child.pid");
  let pid = std::fs::read_to_string(&pid_path)
    .expect("pid file")
    .trim()
    .parse::<i32>()
    .expect("pid");
  pane.kill();
  assert_eq!(pane.status, TtyStatus::Exited(None));
  let deadline = Instant::now() + Duration::from_secs(2);
  loop {
    if let Err(nix::errno::Errno::ESRCH) = nix::sys::signal::kill(Pid::from_raw(pid), None) {
      break;
    }
    assert!(
      Instant::now() < deadline,
      "process {pid} survived force-kill"
    );
    std::thread::sleep(Duration::from_millis(10));
  }
}

#[test]
fn encode_key_forwards_terminal_sequences() {
  let ctrl_c = KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL);
  assert_eq!(encode_key(&ctrl_c), Some(vec![3]));
  let up = KeyEvent::new(KeyCode::Up, KeyModifiers::NONE);
  assert_eq!(encode_key(&up), Some(b"\x1b[A".to_vec()));
  let alt_x = KeyEvent::new(KeyCode::Char('x'), KeyModifiers::ALT);
  assert_eq!(encode_key(&alt_x), Some(vec![0x1b, b'x']));
  let f1 = KeyEvent::new(KeyCode::F(1), KeyModifiers::NONE);
  assert_eq!(encode_key(&f1), Some(b"\x1bOP".to_vec()));
  let mut release = KeyEvent::new(KeyCode::Char('c'), KeyModifiers::NONE);
  release.kind = KeyEventKind::Release;
  assert_eq!(encode_key(&release), None);
}
