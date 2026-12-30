use std::io::{self, Write};

use super::write_line_once;

/// A partial append must not be retried: a rival's complete line could
/// land between writes and turn two valid records into interior poison.
struct ShortWriter {
  writes: usize,
}

impl Write for ShortWriter {
  fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
    self.writes += 1;
    Ok(bytes.len() / 2)
  }

  fn flush(&mut self) -> io::Result<()> {
    Ok(())
  }
}

#[test]
fn short_append_fails_without_a_second_write() {
  let mut writer = ShortWriter { writes: 0 };
  let error = write_line_once(
    &mut writer,
    b"{\"type\":\"request_started\"}\n",
    std::path::Path::new("ledger"),
  )
  .expect_err("a short append must fail");
  assert_eq!(writer.writes, 1);
  assert!(error.to_string().contains("short write"));
}
