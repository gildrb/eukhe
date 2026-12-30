use super::*;

/// Linux's `termios` alone carries the `c_line` line-discipline
/// field (macOS omits it), so the all-zero construction splits by
/// shape; every flag field is identical.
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

/// A tty missing either canonical input or echo reads as not
/// cooked - the exact state the live report described.
#[test]
fn cooked_requires_icanon_and_echo() {
  assert!(!cooked(&attrs_with(0)));
  assert!(!cooked(&attrs_with(libc::ICANON)));
  assert!(!cooked(&attrs_with(libc::ECHO)));
  assert!(cooked(&attrs_with(libc::ICANON | libc::ECHO)));
}

/// The repair rebuilds the `stty sane` mode from any poisoned
/// baseline: the line discipline, echo, and the classic control
/// characters all return.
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
  // Sane never turns ECHOCTL on (stty sane leaves it off).
  assert_eq!(attrs.c_lflag & libc::ECHOCTL, 0);
}
