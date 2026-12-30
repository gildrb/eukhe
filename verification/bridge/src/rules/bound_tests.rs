use super::*;

/// Each decision comes from the compiled core: a head and a tail
/// window of a whole text, a notice, and a tail stream that stores,
/// trims and reads its window.
#[test]
fn the_bounder_decisions_come_from_the_compiled_core() {
  let head = Cap {
    bytes: 5,
    lines: 10,
    tail: false,
  };
  let tail = Cap { tail: true, ..head };
  let mut stream = Stream::open(tail);
  let acts = [stream.out(3, 1, false), stream.out(30, 0, true)];
  assert_eq!(
    (
      slice("ab\ncde\n", head),
      slice("ab\ncde\n", tail),
      notice(true, 4, true),
      notice(false, 4, false),
      stream.takes_skips(),
      acts,
      stream.look(&format!("ab\n{}", "x".repeat(30))),
    ),
    (
      Slice {
        from: 0,
        to: 3,
        dropped_bytes: 4,
        dropped_lines: 1
      },
      Slice {
        from: 3,
        to: 7,
        dropped_bytes: 3,
        dropped_lines: 1
      },
      Some(At::Start),
      None,
      true,
      [Ok(Act::Store), Ok(Act::Trim)],
      Look {
        from: 28,
        to: 33,
        dropped_bytes: 28,
        dropped_lines: 1,
        cut: 27
      },
    )
  );
}

/// The core counts the whole output: a stream at [`NAT_MAX`] bytes or
/// newlines refuses more before the core is asked (past 2^48 - 1 the
/// core would stop the process), and goes on as before.
#[test]
fn a_stream_refuses_output_past_what_the_core_counts() {
  let max = usize::try_from(NAT_MAX).expect("a 64-bit usize");
  let tail = Cap {
    bytes: 5,
    lines: 10,
    tail: true,
  };
  let mut stream = Stream::open(tail);
  assert_eq!(stream.out(max - 1, 0, true), Ok(Act::Trim));
  assert_eq!(stream.out(2, 0, true), Err(StreamError::TooLarge));
  assert_eq!(stream.skip(2, 0, true), Err(StreamError::TooLarge));
  assert_eq!(stream.out(1, 1, false), Ok(Act::Trim));
  assert_eq!(stream.out(0, 0, false), Ok(Act::Trim));
  assert_eq!(stream.out(1, 0, false), Err(StreamError::TooLarge));
  let mut lines = Stream::open(tail);
  assert_eq!(lines.out(1, max, false), Ok(Act::Store));
  assert_eq!(lines.out(1, 1, false), Err(StreamError::TooLarge));
  let mut head = Stream::open(Cap {
    tail: false,
    ..tail
  });
  assert_eq!(head.out(max, 0, true), Ok(Act::Store));
  assert_eq!(head.skip(NAT_MAX, 0, true), Ok(false));
  assert_eq!(head.out(1, 0, true), Err(StreamError::TooLarge));
}
