use std::io::IsTerminal as _;
use std::io::Read as _;
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::Duration;

pub const STDIN_IDLE_TIMEOUT_MS_ENV: &str = "EUKHE_STDIN_TIMEOUT_MS";

const DEFAULT_STDIN_IDLE_TIMEOUT_MS: u64 = 250;
const MAX_STDIN_IDLE_TIMEOUT_MS: u64 = 30_000;

pub fn resolve_stdin_idle_timeout_ms(raw: Option<&str>) -> u64 {
  let Some(raw) = raw.filter(|raw| !raw.is_empty()) else {
    return DEFAULT_STDIN_IDLE_TIMEOUT_MS;
  };
  raw
    .parse::<u64>()
    .map_or(DEFAULT_STDIN_IDLE_TIMEOUT_MS, |value| {
      if value == 0 {
        0
      } else {
        value.min(MAX_STDIN_IDLE_TIMEOUT_MS)
      }
    })
}

pub fn read_piped_stdin(idle_timeout_ms: u64) -> Option<String> {
  if idle_timeout_ms == 0 || std::io::stdin().is_terminal() {
    return None;
  }
  let (sender, receiver) = std::sync::mpsc::channel::<Vec<u8>>();
  std::thread::spawn(move || {
    let mut stdin = std::io::stdin().lock();
    let mut buffer = [0u8; 8192];
    while let Ok(read) = stdin.read(&mut buffer) {
      if read == 0 {
        break;
      }
      if sender.send(buffer[..read].to_vec()).is_err() {
        break;
      }
    }
  });
  let (data, idle_expired) = collect_from(&receiver, idle_timeout_ms);
  if idle_expired {
    eprintln!(
            "stdin did not close within {idle_timeout_ms}ms; continuing without waiting for more piped input"
        );
  }
  let data = String::from_utf8_lossy(&data);
  let trimmed = data.trim();
  (!trimmed.is_empty()).then(|| trimmed.to_string())
}

fn collect_from(receiver: &Receiver<Vec<u8>>, idle_timeout_ms: u64) -> (Vec<u8>, bool) {
  let idle_window = Duration::from_millis(idle_timeout_ms);
  let mut data = Vec::new();
  loop {
    let result = receiver.recv_timeout(idle_window);
    if let Ok(chunk) = result.as_ref() {
      data.extend_from_slice(chunk);
    } else {
      return (data, matches!(result, Err(RecvTimeoutError::Timeout)));
    }
  }
}

#[cfg(test)]
#[path = "piped_stdin_tests.rs"]
mod tests;
