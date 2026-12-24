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
  match File::open("/dev/tty") {
    Ok(tty) => Some(tty),
    Err(_) => File::open(STDIN_TTY_PATH).ok(),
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
mod tests {
  use super::*;

  #[cfg(target_os = "linux")]
  fn attrs_with(lflag: libc::tcflag_t) -> libc::termios {
    libc::termios {
      c_iflag: 0,
      c_oflag: 0,
      c_cflag: 0,
      c_lflag: lflag,
      c_line: 0,
      c_cc: [0; libc::NCCS],
      c_ispeed: 0,
      c_ospeed: 0,
    }
  }

  #[cfg(not(target_os = "linux"))]
  fn attrs_with(lflag: libc::tcflag_t) -> libc::termios {
    libc::termios {
      c_iflag: 0,
      c_oflag: 0,
      c_cflag: 0,
      c_lflag: lflag,
      c_cc: [0; libc::NCCS],
      c_ispeed: 0,
      c_ospeed: 0,
    }
  }

  #[test]
  fn cooked_requires_icanon_and_echo() {
    assert!(!cooked(&attrs_with(0)));
    assert!(!cooked(&attrs_with(libc::ICANON)));
    assert!(!cooked(&attrs_with(libc::ECHO)));
    assert!(cooked(&attrs_with(libc::ICANON | libc::ECHO)));
  }

  #[test]
  fn sane_restores_the_line_discipline_and_control_chars() {
    let mut attrs = attrs_with(0);
    attrs.c_iflag = libc::IGNCR | libc::ISTRIP;
    make_sane(&mut attrs);
    assert!(cooked(&attrs));
    assert_eq!(attrs.c_iflag & libc::ICRNL, libc::ICRNL);
    assert_eq!(
      attrs.c_oflag & (libc::OPOST | libc::ONLCR),
      libc::OPOST | libc::ONLCR
    );
    assert_eq!(attrs.c_lflag & libc::ISIG, libc::ISIG);
    assert_eq!(attrs.c_cc[libc::VERASE], 127);
    assert_eq!(attrs.c_cc[libc::VEOF], 4);
    assert_eq!(attrs.c_cc[libc::VMIN], 1);
    assert_eq!(attrs.c_lflag & libc::ECHOCTL, 0);
  }
}
