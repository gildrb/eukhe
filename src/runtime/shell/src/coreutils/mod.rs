mod files;
mod grep;
mod text;

use std::io::{Read, Write};
use std::path::Path;

pub(crate) const BROKEN_PIPE: i32 = 141;

pub(crate) struct Io<'a> {
  pub stdin: &'a mut dyn Read,
  pub stdout: &'a mut dyn Write,
  pub stderr: &'a mut dyn Write,
  pub cancelled: &'a dyn Fn() -> bool,
}

#[derive(Clone, Copy)]
struct DirectoryBudget {
  entries: usize,
  bytes: usize,
}

impl Default for DirectoryBudget {
  fn default() -> Self {
    Self {
      entries: 131_072,
      bytes: 16 * 1024 * 1024,
    }
  }
}

impl DirectoryBudget {
  fn reserve(&mut self, bytes: usize) -> std::io::Result<()> {
    if self.entries == 0 || bytes > self.bytes {
      return Err(std::io::Error::other(
        "too many directory entries to sort (131072 entries or 16 MiB); select a smaller directory",
      ));
    }
    self.entries -= 1;
    self.bytes -= bytes;
    Ok(())
  }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Output {
  pub stdout: Vec<u8>,
  pub stderr: Vec<u8>,
  pub status: i32,
}

impl Output {
  fn fail(&mut self, name: &str, text: &str, status: i32) {
    message(&mut self.stderr, name, text);
    self.status = status;
  }

  fn deliver(self, name: &str, io: &mut Io) -> i32 {
    if let Err(error) = io.stdout.write_all(&self.stdout) {
      return broken(name, &error, io.stderr);
    }
    let _ = io.stderr.write_all(&self.stderr);
    self.status
  }
}

fn message(stderr: &mut dyn Write, name: &str, message: &str) {
  let _ = writeln!(stderr, "{name}: {message}");
}

fn broken(name: &str, error: &std::io::Error, stderr: &mut dyn Write) -> i32 {
  if error.kind() == std::io::ErrorKind::BrokenPipe {
    return BROKEN_PIPE;
  }
  message(stderr, name, &format!("write error: {}", reason(error)));
  1
}

fn reason(error: &std::io::Error) -> String {
  const MESSAGES: &[(std::io::ErrorKind, &str)] = &[
    (std::io::ErrorKind::NotFound, "No such file or directory"),
    (std::io::ErrorKind::PermissionDenied, "Permission denied"),
    (std::io::ErrorKind::AlreadyExists, "File exists"),
    (std::io::ErrorKind::IsADirectory, "Is a directory"),
    (std::io::ErrorKind::NotADirectory, "Not a directory"),
    (std::io::ErrorKind::DirectoryNotEmpty, "Directory not empty"),
    (std::io::ErrorKind::BrokenPipe, "Broken pipe"),
  ];
  MESSAGES
    .iter()
    .find_map(|&(kind, message)| (error.kind() == kind).then_some(message))
    .map_or_else(|| error.to_string(), str::to_owned)
}

#[derive(Default)]
struct Options<'a> {
  set: String,
  operands: Vec<&'a str>,
  patterns: Vec<&'a str>,
}

#[derive(Clone, Copy)]
enum Syntax {
  Short(&'static str),
  Grep,
}

fn flags(arg: &str) -> Option<&str> {
  arg.strip_prefix('-').filter(|flags| !flags.is_empty())
}

fn operands_or<'a>(operands: &'a [&'a str], default: &'a [&'a str]) -> &'a [&'a str] {
  if operands.is_empty() {
    default
  } else {
    operands
  }
}

fn options(args: &[String], syntax: Syntax) -> Option<Options<'_>> {
  let (allowed, grep) = match syntax {
    Syntax::Short(letters) => (letters, false),
    Syntax::Grep => ("ivnclqsrRFEwxhH", true),
  };
  let mut parsed = Options::default();
  let mut rest = args.iter().map(String::as_str);
  while let Some(arg) = rest.next() {
    if arg == "--" {
      parsed.operands.extend(rest);
      break;
    }
    let Some(flags) = flags(arg) else {
      parsed.operands.push(arg);
      continue;
    };
    if grep {
      if flags == "e" {
        parsed.patterns.push(rest.next()?);
        continue;
      }
      if flags.starts_with("-color") {
        continue;
      }
    }
    if !flags.chars().all(|flag| allowed.contains(flag)) {
      return None;
    }
    parsed.set.push_str(flags);
  }
  Some(parsed)
}

type FileCommand = fn(Options<'_>, &Path) -> Output;

const FILE_COMMANDS: [(&str, &str, FileCommand); 6] = [
  ("mkdir", "p", files::mkdir),
  ("rm", "rRf", files::rm),
  ("rmdir", "", files::rmdir),
  ("touch", "", files::touch),
  ("cp", "rR", files::cp),
  ("mv", "", files::mv),
];

/// Run `words` in process on `io`: its exit status, or `None` (before
/// any I/O) when it needs the external program.
pub(crate) fn run(words: &[String], cwd: &Path, io: &mut Io) -> Option<i32> {
  let (name, args) = words.split_first()?;
  let files = |allowed, command: FileCommand| {
    options(args, Syntax::Short(allowed)).map(|opts| command(opts, cwd))
  };
  let out = match name.as_str() {
    "true" | ":" => return Some(0),
    "false" => return Some(1),
    "echo" => text::echo(args),
    "pwd" if args.is_empty() => Some(Output {
      stdout: format!("{}\n", cwd.display()).into_bytes(),
      ..Output::default()
    }),
    "ls" => return Some(files::ls(options(args, Syntax::Short("1aA"))?, cwd, io)),
    "cat" => return text::cat(args, cwd, io),
    "head" | "tail" => return text::head_tail(name, args, cwd, io),
    "wc" => return text::wc(args, cwd, io),
    "grep" => return grep::grep(args, cwd, io),
    _ => {
      let (_, allowed, command) = FILE_COMMANDS
        .iter()
        .find(|(known, _, _)| *known == name.as_str())?;
      files(allowed, *command)
    }
  }?;
  Some(out.deliver(name, io))
}

#[cfg(test)]
fn captured(words: &[String], cwd: &Path, stdin: &[u8]) -> Option<Output> {
  let (mut stdout, mut stderr) = (Vec::new(), Vec::new());
  let status = run(
    words,
    cwd,
    &mut Io {
      stdin: &mut &stdin[..],
      stdout: &mut stdout,
      stderr: &mut stderr,
      cancelled: &|| false,
    },
  )?;
  Some(Output {
    stdout,
    stderr,
    status,
  })
}

#[test]
fn option_boundaries_and_partial_failures() {
  let dir = tempfile::tempdir().unwrap();
  let cwd = dir.path();
  std::fs::write(cwd.join("-n"), b"one\ntwo").unwrap();
  let run = |words: &[&str]| {
    let argv: Vec<_> = words.iter().map(ToString::to_string).collect();
    captured(&argv, cwd, b"one\ntwo\nthree")
  };
  let output = |stdout: &str, stderr: &str, status| {
    Some(Output {
      stdout: stdout.as_bytes().to_vec(),
      stderr: stderr.as_bytes().to_vec(),
      status,
    })
  };
  assert_eq!(
    run(&["cat", "missing", "-", "--", "-n"]),
    output(
      "one\ntwo\nthreeone\ntwo",
      "cat: missing: No such file or directory\n",
      1
    )
  );
  assert_eq!(run(&["wc", "-w", "--", "-n"]), output("2 -n\n", "", 0));
  assert_eq!(run(&["wc", "-ll"]), None);
  assert_eq!(run(&["head", "-2", "-", "-n1"]), output("one\n", "", 0));
  assert_eq!(run(&["tail", "-n", "2"]), output("two\nthree", "", 0));
  assert_eq!(run(&["tail", "--", "-n"]), None);
  assert_eq!(
    run(&["head", "missing"]),
    output(
      "",
      "head: cannot open 'missing' for reading: No such file or directory\n",
      1
    )
  );
  assert_eq!(run(&["grep", "-e", "--", "--", "-n"]), output("", "", 1));
  assert_eq!(
    run(&["grep", "-qlc", "one", "missing", "-"]),
    output("", "grep: missing: No such file or directory\n", 0)
  );
  assert_eq!(run(&["touch", "later", "-x"]), None);
  assert!(!cwd.join("later").exists());
  assert_eq!(
    run(&["mv", "one", "two", "missing"]),
    output("", "mv: target 'missing': Not a directory\n", 1)
  );
}

#[test]
fn head_stops_reading_as_soon_as_the_first_byte_hits_a_closed_pipe() {
  let (first, mut writer) = std::io::pipe().unwrap();
  writer.write_all(b"x").unwrap();
  drop(writer);
  let mut rest = std::io::repeat(b'y').take(8 * 1024 * 1024);
  let mut stdin = first.chain(&mut rest);
  let (reader, mut stdout) = std::io::pipe().unwrap();
  drop(reader);
  let mut stderr = Vec::new();
  let status = run(
    &["head".into(), "-1".into()],
    Path::new("."),
    &mut Io {
      stdin: &mut stdin,
      stdout: &mut stdout,
      stderr: &mut stderr,
      cancelled: &|| false,
    },
  );
  assert_eq!(status, Some(BROKEN_PIPE));
  assert_eq!(stderr, b"");
  assert_eq!(rest.limit(), 8 * 1024 * 1024);
}

#[test]
fn head_preserves_binary_lines_and_stops_at_the_requested_newline() {
  let mut long = vec![0xff; 64 * 1024];
  long.extend_from_slice(b"\0\r\n\nlast");
  for (count, expected) in [
    ("-0", &long[..0]),
    ("-2", &long[..long.len() - 4]),
    ("-3", &long[..]),
    ("-4", &long[..]),
  ] {
    let result = captured(&["head".into(), count.into()], Path::new("."), &long).unwrap();
    assert_eq!(result.status, 0);
    assert_eq!(result.stderr, b"");
    assert_eq!(result.stdout, expected);
  }
}

#[test]
fn tail_cancellation_stops_mid_record() {
  let (reader, mut writer) = std::io::pipe().unwrap();
  writer.write_all(b"partial").unwrap();
  drop(writer);
  let mut rest = std::io::repeat(0).take(128 * 1024);
  let mut stdin = reader.chain(&mut rest);
  let seen = std::cell::Cell::new(false);
  let mut stdout = Vec::new();
  let mut stderr = Vec::new();
  let status = run(
    &["tail".into(), "-n1".into()],
    Path::new("."),
    &mut Io {
      stdin: &mut stdin,
      stdout: &mut stdout,
      stderr: &mut stderr,
      cancelled: &|| seen.replace(true),
    },
  );
  assert_eq!(status, Some(130));
  assert_eq!(rest.limit(), 128 * 1024);
  assert!(stdout.is_empty() && stderr.is_empty());
}
