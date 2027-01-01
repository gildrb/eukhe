use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::Path;

use super::{broken, flags, message, operands_or, options, reason, Io, Output, Syntax};

pub(super) fn echo(args: &[String]) -> Option<Output> {
  let (newline, words) = if let Some(flag) = args.first().and_then(|arg| flags(arg)) {
    if flag == "n" {
      (false, &args[1..])
    } else {
      return None;
    }
  } else {
    (true, args)
  };
  let mut stdout = words.join(" ").into_bytes();
  if newline {
    stdout.push(b'\n');
  }
  Some(Output {
    stdout,
    ..Output::default()
  })
}

enum Failure {
  Open(std::io::Error),
  Read(std::io::Error),
  Write(std::io::Error),
}

fn stream(
  name: &str,
  operands: &[&str],
  cwd: &Path,
  io: &mut Io,
  mut process: impl FnMut(&mut dyn Read, &mut dyn Write) -> Result<(), Failure>,
) -> i32 {
  let mut status = 0;
  for &operand in operands_or(operands, &["-"]) {
    let result = if operand == "-" {
      process(io.stdin, io.stdout)
    } else {
      std::fs::File::open(cwd.join(operand))
        .map_err(Failure::Open)
        .and_then(|mut file| process(&mut file, io.stdout))
    };
    let text = match result {
      Ok(()) => continue,
      Err(Failure::Write(error)) => return broken(name, &error, io.stderr),
      Err(Failure::Open(error)) if matches!(name, "head" | "tail") => {
        format!("cannot open '{operand}' for reading: {}", reason(&error))
      }
      Err(Failure::Open(error) | Failure::Read(error)) => {
        format!("{operand}: {}", reason(&error))
      }
    };
    message(io.stderr, name, &text);
    status = 1;
  }
  status
}

fn blocks(
  input: &mut dyn Read,
  mut consume: impl FnMut(&[u8]) -> std::io::Result<()>,
) -> Result<(), Failure> {
  let mut buffer = [0u8; 16 * 1024];
  loop {
    match input.read(&mut buffer) {
      Ok(0) => return Ok(()),
      Ok(read) => consume(&buffer[..read]).map_err(Failure::Write)?,
      Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
      Err(error) => return Err(Failure::Read(error)),
    }
  }
}

pub(super) fn cat(args: &[String], cwd: &Path, io: &mut Io) -> Option<i32> {
  let options = options(args, Syntax::Short(""))?;
  Some(stream(
    "cat",
    &options.operands,
    cwd,
    io,
    |input, output| blocks(input, |bytes| output.write_all(bytes)),
  ))
}

fn head(input: &mut dyn Read, output: &mut dyn Write, mut remaining: usize) -> Result<(), Failure> {
  let mut reader = BufReader::new(input);
  while remaining != 0 {
    let bytes = match reader.fill_buf() {
      Ok([]) => break,
      Ok(bytes) => bytes,
      Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
      Err(error) => return Err(Failure::Read(error)),
    };
    for (index, &byte) in bytes.iter().enumerate() {
      if byte == b'\n' {
        remaining -= 1;
        if remaining == 0 {
          return output.write_all(&bytes[..=index]).map_err(Failure::Write);
        }
      }
    }
    output.write_all(bytes).map_err(Failure::Write)?;
    let consumed = bytes.len();
    reader.consume(consumed);
  }
  Ok(())
}

pub(super) fn head_tail(name: &str, args: &[String], cwd: &Path, io: &mut Io) -> Option<i32> {
  let mut count = 10usize;
  let mut operand = None;
  let mut rest = args.iter().map(String::as_str);
  while let Some(arg) = rest.next() {
    if let Some(flag) = flags(arg) {
      let value = if flag == "n" {
        rest.next()?
      } else {
        flag.strip_prefix('n').unwrap_or(flag)
      };
      count = value.parse().ok()?;
    } else if operand.replace(arg).is_some() {
      return None;
    }
  }
  Some(stream(
    name,
    operand.as_slice(),
    cwd,
    io,
    |input, output| {
      if name == "head" {
        return head(input, output, count);
      }
      let mut lines = BufReader::new(input);
      let mut kept = VecDeque::new();
      let mut line = Vec::new();
      while lines.read_until(b'\n', &mut line).map_err(Failure::Read)? != 0 {
        kept.push_back(line);
        line = if kept.len() > count {
          kept.pop_front().unwrap_or_default()
        } else {
          Vec::new()
        };
        line.clear();
      }
      for line in kept {
        output.write_all(&line).map_err(Failure::Write)?;
      }
      Ok(())
    },
  ))
}

pub(super) fn wc(args: &[String], cwd: &Path, io: &mut Io) -> Option<i32> {
  let opts = options(args, Syntax::Short("lwc"))?;
  if opts.set.len() != 1 || opts.operands.len() > 1 {
    return None;
  }
  Some(stream("wc", &opts.operands, cwd, io, |input, output| {
    let mut count = 0usize;
    let mut in_word = false;
    blocks(input, |bytes| {
      match opts.set.as_str() {
        "l" => {
          for &byte in bytes {
            count += usize::from(byte == b'\n');
          }
        }
        "w" => {
          for byte in bytes {
            let space = byte.is_ascii_whitespace();
            count += usize::from(!space && !in_word);
            in_word = !space;
          }
        }
        _ => count += bytes.len(),
      }
      Ok(())
    })?;
    let line = opts
      .operands
      .first()
      .filter(|operand| **operand != "-")
      .map_or_else(
        || format!("{count}\n"),
        |operand| format!("{count} {operand}\n"),
      );
    output.write_all(line.as_bytes()).map_err(Failure::Write)
  }))
}
