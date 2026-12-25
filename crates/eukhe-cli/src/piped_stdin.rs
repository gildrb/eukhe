use std::io::IsTerminal as _;
use std::io::Read as _;
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::Duration;

/// Env override for the no-input window of a non-interactive stdin read,
/// in milliseconds. `0` skips the read entirely; values above the cap are
/// clamped (TS `EUKHE_STDIN_TIMEOUT_MS`).
pub const STDIN_IDLE_TIMEOUT_MS_ENV: &str = "EUKHE_STDIN_TIMEOUT_MS";

const DEFAULT_STDIN_IDLE_TIMEOUT_MS: u64 = 250;
const MAX_STDIN_IDLE_TIMEOUT_MS: u64 = 30_000;

/// TS `resolveStdinIdleTimeoutMs`: absent, empty, or non-numeric/negative
/// values fall back to the default; `0` opts out; the cap clamps.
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

/// Read all content from a piped stdin without ever hanging the boot
/// (TS `readPipedStdin`): TTY stdin reads nothing, an empty read is
/// `None`, and a non-TTY stdin that stays silent past the idle window
/// gives up with the TS stderr notice (the reader thread parks on the
/// stream; nothing else reads stdin in the modes that reach here).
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
  // Node decodes the stream as UTF-8 while reading (lossy on invalid
  // sequences) and returns `data.trim() || undefined`.
  let data = String::from_utf8_lossy(&data);
  let trimmed = data.trim();
  (!trimmed.is_empty()).then(|| trimmed.to_string())
}

/// Drain chunks until EOF or the idle window lapses: the collected bytes
/// and whether the window (not EOF) ended the read. A live producer
/// resets the window on every chunk (TS `scheduleIdleTimeout` re-arms on
/// each `data` event); only silence expires it.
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
