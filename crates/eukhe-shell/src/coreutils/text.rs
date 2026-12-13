//! `echo`, `cat`, `head`, `tail`, `wc`. The last four stream their input.

use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::Path;

use super::{broken, message, options, reason, Io, Output, Syntax};

pub(super) fn echo(args: &[String]) -> Option<Output> {
    let (newline, words) = match args.first().map(String::as_str) {
        Some("-n") => (false, &args[1..]),
        Some(first) if first.starts_with('-') && first.len() > 1 => return None,
        Some(_) | None => (true, args),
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

/// A failed copy: opening or reading the input, or writing the output.
enum Failure {
    Open(std::io::Error),
    Read(std::io::Error),
    Write(std::io::Error),
}

/// One operand's input: stdin for `-`, else the opened file. Failed
/// inputs do not stop `cat` reading later ones; a closed output does.
fn stream(
    name: &str,
    operands: &[&str],
    cwd: &Path,
    io: &mut Io,
    mut process: impl FnMut(&mut dyn Read, &mut dyn Write) -> Result<(), Failure>,
) -> i32 {
    let operands = if operands.is_empty() {
        &["-"][..]
    } else {
        operands
    };
    let mut status = 0;
    for &operand in operands {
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

/// Copy or count the input as it arrives.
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

/// `head`/`tail` with `-n N`, `-nN`, `-N`, on one operand or stdin.
/// `head` reads only the lines it writes.
pub(super) fn head_tail(name: &str, args: &[String], cwd: &Path, io: &mut Io) -> Option<i32> {
    let mut count = 10usize;
    let mut operand = None;
    let mut rest = args.iter().map(String::as_str);
    while let Some(arg) = rest.next() {
        if let Some(flag) = arg.strip_prefix('-').filter(|flag| !flag.is_empty()) {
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
    let tail = name == "tail";
    Some(stream(
        name,
        operand.as_slice(),
        cwd,
        io,
        |input, output| {
            let mut lines = BufReader::new(input);
            let mut kept = VecDeque::new();
            let mut line = Vec::new();
            let mut taken = 0;
            while tail || taken < count {
                if lines.read_until(b'\n', &mut line).map_err(Failure::Read)? == 0 {
                    break;
                }
                if tail {
                    kept.push_back(line);
                    line = if kept.len() > count {
                        kept.pop_front().unwrap_or_default()
                    } else {
                        Vec::new()
                    };
                } else {
                    output.write_all(&line).map_err(Failure::Write)?;
                    taken += 1;
                }
                line.clear();
            }
            for line in kept {
                output.write_all(&line).map_err(Failure::Write)?;
            }
            Ok(())
        },
    ))
}

/// `wc` with one of `-l`, `-w`, `-c` on one operand or stdin.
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
        let line = match opts.operands.first() {
            Some(operand) if *operand != "-" => format!("{count} {operand}\n"),
            _ => format!("{count}\n"),
        };
        output.write_all(line.as_bytes()).map_err(Failure::Write)
    }))
}
