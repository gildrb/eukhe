use std::io::{IsTerminal, Stdout, Write};

/// Synchronized-output release (mode 2026 off): the frame paint brackets
/// its row diff in begin/end pairs, so an exit landing between them must
/// release the pending-update hold.
const SYNC_OUTPUT_OFF: &[u8] = b"\x1b[?2026l";
/// The SGR reset: a styled write cut short by a crash would otherwise
/// color everything the shell prints after the exit.
const SGR_RESET: &[u8] = b"\x1b[0m";
/// Autowrap on: the inline terminal turns it off for each frame's write.
const AUTOWRAP_ON: &[u8] = b"\x1b[?7h";

/// Test observation for the restore attempts (the unwind guard and the
/// error-path wiring assert it; headless pipes gate the writes off).
#[cfg(test)]
pub(crate) static RESTORE_ATTEMPTS: std::sync::atomic::AtomicUsize =
  std::sync::atomic::AtomicUsize::new(0);

/// Serializes the tests that read [`RESTORE_ATTEMPTS`]: the counter is
/// process-global and the test threads run in parallel, so a reader must
/// hold this lock across its read window (the unwind-guard test's
/// `catch_unwind` and the interactive error-path test's run both take it).
#[cfg(test)]
pub(crate) static TEST_STATE_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// The one best-effort exit restore: the full sequence above, with no
/// inline flush. Idempotent -- every mode release is gated on its own
/// process-global flag, so a restore after a deliberate teardown only
/// re-emits the two unconditional bytes (`?2026l`, SGR reset) and the
/// cursor show. A no-op off a terminal (headless harness pipes).
pub(crate) fn restore_terminal() {
  #[cfg(test)]
  RESTORE_ATTEMPTS.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
  eukhe_types::platform::terminal::restart_output();
  let mut out = std::io::stdout();
  crate::enhanced_keys::release_for_exit();
  crate::input::request_reader_stop();
  if out.is_terminal() {
    crate::enhanced_keys::drain_for_exit(&mut out);
    let _ = crate::enhanced_keys::disable(&mut out);
    // The stale-level drain: bare kitty pops a mode-counting relay
    // keeps (see enhanced_keys::pop_stale_levels).
    crate::enhanced_keys::pop_stale_levels(&mut out);
    let _ = out.write_all(SYNC_OUTPUT_OFF);
    let _ = out.write_all(SGR_RESET);
    let _ = out.write_all(AUTOWRAP_ON);
    if !crate::screen_mode::leave_alt_screen(&mut out) {
      crate::inline_term::park_below_live(&mut out);
    }
    let _ = crossterm::execute!(out, crossterm::cursor::Show);
  }
  let _ = crossterm::terminal::disable_raw_mode();
  let _ = report_cooked_repair();
  let _ = out.flush();
}

/// The shared exit tail: synchronized output off, SGR reset, cursor show,
/// raw mode off, then the cooked-tty verification and repair. The
/// deliberate teardown (`Renderer::finish`) runs the drain, the mode
/// releases, and the live-area release, and ends through here, so every
/// exit path lands in the same terminal state.
///
/// Each completed write reports exit-path progress: on a slow terminal
/// these tail writes block behind the flush draining the pty, and the
/// exit guard's watchdog must read that block-and-complete as movement
/// (a terminal still draining), not as a stalled shutdown -- a forced
/// exit here would cut the terminal restore in half.
pub(crate) fn terminal_release_tail(out: &mut Stdout) {
  eukhe_types::platform::terminal::restart_output();
  // The stale-level drain: bare kitty pops a mode-counting relay keeps
  // (see enhanced_keys::pop_stale_levels).
  crate::enhanced_keys::pop_stale_levels(out);
  let _ = out.write_all(SYNC_OUTPUT_OFF);
  let _ = out.write_all(SGR_RESET);
  let _ = crossterm::execute!(out, crossterm::cursor::Show);
  crate::exit_guard::note_exit_progress();
  let _ = crossterm::terminal::disable_raw_mode();
  let _ = report_cooked_repair();
  let _ = out.flush();
  crate::exit_guard::note_exit_progress();
}

/// The repair notice goes through a fallible write: `eprintln!` panics
/// when stderr is gone, and a panic inside the unwind guard's restore
/// would abort the process mid-restore -- exactly when the terminal is
/// half-handed-back.
fn report_cooked_repair() -> std::io::Result<()> {
  if eukhe_types::platform::terminal::ensure_cooked_tty()
    == eukhe_types::platform::terminal::TtyCooked::Repaired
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

/// Fire the exit restore when a TUI surface unwinds: a panic between the
/// surface mount and its deliberate teardown must still hand the terminal
/// back whole when the process dies on the unwind.
///
/// A `std::panic::set_hook` cannot carry this contract: tokio catches
/// task-level panics (the process lives on with a restored-but-live UI --
/// a cooked tty under a running surface is its own corruption), so the
/// guard rides the surface frame and the unwind crosses this drop exactly
/// when the surface frame is actually dying.
pub(crate) struct SurfaceRestore;

impl SurfaceRestore {
  /// Arm the guard for one surface: place it next to the surface's
  /// mount; it acts only while a panic unwinds through its scope.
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
mod tests {
  use super::*;

  fn attempts() -> usize {
    RESTORE_ATTEMPTS.load(std::sync::atomic::Ordering::SeqCst)
  }

  #[test]
  fn the_unwind_guard_fires_only_while_unwinding() {
    let _state = TEST_STATE_LOCK.lock();
    let before = attempts();
    {
      // A normal scope -- no unwind -- must stay silent: a live
      // surface restoring on its own would corrupt the running UI.
      let _guard = SurfaceRestore::armed();
    }
    assert_eq!(attempts(), before, "a normal drop never restores");
    let result = std::panic::catch_unwind(|| {
      let _guard = SurfaceRestore::armed();
      panic!("surface panic");
    });
    assert!(result.is_err(), "the probe panic must unwind");
    assert_eq!(
      attempts(),
      before + 1,
      "the unwind guard fired the one exit restore"
    );
  }
}
