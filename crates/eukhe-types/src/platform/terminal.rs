use std::fs::File;
use std::io;

use nix::sys::termios::{tcflow, tcgetattr, tcsetattr, FlowArg, SetArg, Termios};

const SANE_CONTROL_CHARS: [(usize, u8); 12] = [
  (libc::VINTR, 3),
  (libc::VQUIT, 28),
  (libc::VERASE, 127),
  (libc::VKILL, 21),
  (libc::VEOF, 4),
  (libc::VSTART, 17),
  (libc::VSTOP, 19),
  (libc::VSUSP, 26),
  (libc::VREPRINT, 18),
  (libc::VWERASE, 23),
  (libc::VLNEXT, 22),
  (libc::VMIN, 1),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TtyCooked {
  AlreadyCooked,
  Repaired,
  Unavailable,
}

fn cooked(attrs: &libc::termios) -> bool {
  attrs.c_lflag & (libc::ICANON | libc::ECHO) == (libc::ICANON | libc::ECHO)
}

#[cfg(target_os = "linux")]
const OLCUC: libc::tcflag_t = libc::OLCUC;
#[cfg(target_os = "macos")]
const OLCUC: libc::tcflag_t = 0;

fn make_sane(attrs: &mut libc::termios) {
  attrs.c_iflag &=
    !(libc::IGNBRK | libc::BRKINT | libc::PARMRK | libc::ISTRIP | libc::INLCR | libc::IGNCR);
  attrs.c_iflag |= libc::ICRNL | libc::IXON;
  attrs.c_oflag &= !(libc::OCRNL | OLCUC | libc::OFILL);
  attrs.c_oflag |= libc::OPOST | libc::ONLCR;
  attrs.c_lflag &= !(libc::ECHONL | libc::ECHOCTL);
  attrs.c_lflag |=
    libc::ISIG | libc::ICANON | libc::ECHO | libc::ECHOE | libc::ECHOK | libc::IEXTEN;
  for (index, value) in SANE_CONTROL_CHARS {
    attrs.c_cc[index] = value;
  }
}

#[cfg(target_os = "linux")]
const STDIN_TTY_PATH: &str = "/proc/self/fd/0";
#[cfg(target_os = "macos")]
const STDIN_TTY_PATH: &str = "/dev/fd/0";

fn tty() -> Option<File> {
  if let Ok(tty) = File::open("/dev/tty") {
    Some(tty)
  } else {
    File::open(STDIN_TTY_PATH).ok()
  }
}

pub fn restart_output() {
  let Some(tty) = tty() else {
    return;
  };
  let Ok(attrs) = tcgetattr(&tty) else {
    return;
  };
  let restored = attrs.clone();
  let mut lifted = libc::termios::from(attrs);
  lifted.c_iflag &= !libc::IXON;
  if tcsetattr(&tty, SetArg::TCSANOW, &Termios::from(lifted)).is_ok() {
    let _ = tcsetattr(&tty, SetArg::TCSANOW, &restored);
  }
  let _ = tcflow(&tty, FlowArg::TCOON);
}

#[must_use]
pub fn ensure_cooked_tty() -> TtyCooked {
  let Some(tty) = tty() else {
    return TtyCooked::Unavailable;
  };
  let Ok(current) = tcgetattr(&tty) else {
    return TtyCooked::Unavailable;
  };
  let mut attrs = libc::termios::from(current);
  if cooked(&attrs) {
    return TtyCooked::AlreadyCooked;
  }
  make_sane(&mut attrs);
  if tcsetattr(&tty, SetArg::TCSANOW, &Termios::from(attrs)).is_err() {
    let _ = io::Write::write_all(
      &mut io::stderr(),
      b"Eukhe: a raw terminal could not be repaired.\n",
    );
    return TtyCooked::Unavailable;
  }
  TtyCooked::Repaired
}

#[cfg(test)]
#[path = "terminal_tests.rs"]
mod tests;
