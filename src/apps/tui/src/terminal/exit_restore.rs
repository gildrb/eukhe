use std::io::{IsTerminal, Stdout, Write};

const SYNC_OUTPUT_OFF: &[u8] = b"\x1b[?2026l";
const SGR_RESET: &[u8] = b"\x1b[0m";
const AUTOWRAP_ON: &[u8] = b"\x1b[?7h";

#[cfg(test)]
pub(crate) static RESTORE_ATTEMPTS: std::sync::atomic::AtomicUsize =
  std::sync::atomic::AtomicUsize::new(0);

#[cfg(test)]
pub(crate) static TEST_STATE_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

pub(crate) fn restore_terminal() {
  #[cfg(test)]
  RESTORE_ATTEMPTS.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
  eukhe_platform::terminal::restart_output();
  let mut out = std::io::stdout();
  crate::terminal::enhanced_keys::release_for_exit();
  crate::input::events::request_reader_stop();
  if out.is_terminal() {
    crate::terminal::enhanced_keys::drain_for_exit(&mut out);
    let _ = crate::terminal::enhanced_keys::disable(&mut out);
    crate::terminal::enhanced_keys::pop_stale_levels(&mut out);
    let _ = out.write_all(SYNC_OUTPUT_OFF);
    let _ = out.write_all(SGR_RESET);
    let _ = out.write_all(AUTOWRAP_ON);
    if !crate::terminal::screen_mode::leave_alt_screen(&mut out) {
      crate::terminal::inline_term::park_below_live(&mut out);
    }
    let _ = crossterm::execute!(out, crossterm::cursor::Show);
  }
  let _ = crossterm::terminal::disable_raw_mode();
  let _ = report_cooked_repair();
  let _ = out.flush();
}

pub(crate) fn terminal_release_tail(out: &mut Stdout) {
  eukhe_platform::terminal::restart_output();
  crate::terminal::enhanced_keys::pop_stale_levels(out);
  let _ = out.write_all(SYNC_OUTPUT_OFF);
  let _ = out.write_all(SGR_RESET);
  let _ = crossterm::execute!(out, crossterm::cursor::Show);
  crate::terminal::exit_guard::note_exit_progress();
  let _ = crossterm::terminal::disable_raw_mode();
  let _ = report_cooked_repair();
  let _ = out.flush();
  crate::terminal::exit_guard::note_exit_progress();
}

fn report_cooked_repair() -> std::io::Result<()> {
  if eukhe_platform::terminal::ensure_cooked_tty() == eukhe_platform::terminal::TtyCooked::Repaired
  {
    use std::io::Write;
    writeln!(
      std::io::stderr(),
      "Eukhe: repaired a raw terminal left by a previous run."
    )
  } else {
    Ok(())
  }
}

pub(crate) struct SurfaceRestore;

impl SurfaceRestore {
  pub(crate) fn armed() -> Self {
    SurfaceRestore
  }
}

impl Drop for SurfaceRestore {
  fn drop(&mut self) {
    if std::thread::panicking() {
      restore_terminal();
    }
  }
}

#[cfg(test)]
mod tests;
