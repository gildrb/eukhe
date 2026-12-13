//! The shell's own coreutils: the common commands with their common
//! options, in process. [`run`] answers `None` for a command or option it
//! does not implement, before it reads or writes anything; the step then
//! runs the external program on the same streams.
//!
//! The commands that read input (`cat`, `head`, `tail`, `wc`, `grep`)
//! stream it: `head` stops reading when it has its lines, so its input
//! pipe closes. A write to a closed pipe ends a command with status 141,
//! as SIGPIPE ends a program.
//!
//! `ls` sorts names by byte (as `LC_ALL=C`), `grep -r` walks in name
//! order; messages follow GNU coreutils.

mod files;
mod grep;
mod text;

use std::io::{Read, Write};
use std::path::Path;

/// The status of a command that wrote to a closed pipe (128 + SIGPIPE).
pub(crate) const BROKEN_PIPE: i32 = 141;

/// The streams of one command.
pub(crate) struct Io<'a> {
    pub stdin: &'a mut dyn Read,
    pub stdout: &'a mut dyn Write,
    pub stderr: &'a mut dyn Write,
}

/// What one command that does not stream wrote, and its exit status.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Output {
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    pub status: i32,
}

impl Output {
    /// Add a `name: message` line to stderr and fail with `status`.
    fn fail(&mut self, name: &str, text: &str, status: i32) {
        message(&mut self.stderr, name, text);
        self.status = status;
    }

    /// Write the output to `io`; the command's status.
    fn deliver(self, name: &str, io: &mut Io) -> i32 {
        if let Err(error) = io.stdout.write_all(&self.stdout) {
            return broken(name, &error, io.stderr);
        }
        // A closed stderr loses only the messages.
        let _ = io.stderr.write_all(&self.stderr);
        self.status
    }
}

/// Write a `name: message` line to `stderr` (a closed stderr loses it).
fn message(stderr: &mut dyn Write, name: &str, message: &str) {
    let _ = writeln!(stderr, "{name}: {message}");
}

/// The status of a command whose output could not be written: a closed
/// pipe ends it as SIGPIPE ends a program; another error is reported.
fn broken(name: &str, error: &std::io::Error, stderr: &mut dyn Write) -> i32 {
    if error.kind() == std::io::ErrorKind::BrokenPipe {
        return BROKEN_PIPE;
    }
    message(stderr, name, &format!("write error: {}", reason(error)));
    1
}

/// GNU's wording of an I/O error.
fn reason(error: &std::io::Error) -> String {
    match error.kind() {
        std::io::ErrorKind::NotFound => "No such file or directory".to_string(),
        std::io::ErrorKind::PermissionDenied => "Permission denied".to_string(),
        std::io::ErrorKind::AlreadyExists => "File exists".to_string(),
        std::io::ErrorKind::IsADirectory => "Is a directory".to_string(),
        std::io::ErrorKind::NotADirectory => "Not a directory".to_string(),
        std::io::ErrorKind::DirectoryNotEmpty => "Directory not empty".to_string(),
        std::io::ErrorKind::BrokenPipe => "Broken pipe".to_string(),
        _ => error.to_string(),
    }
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

/// A lone `-` is an operand, even for commands with their own option grammar.
fn flags(arg: &str) -> Option<&str> {
    arg.strip_prefix('-').filter(|flags| !flags.is_empty())
}

/// Defaults apply only when no operand was given, not to an empty name.
fn operands_or<'a>(operands: &'a [&'a str], default: &'a [&'a str]) -> &'a [&'a str] {
    if operands.is_empty() {
        default
    } else {
        operands
    }
}

/// Single-letter flags and operands, interspersed until `--`. Only grep
/// accepts `-e PATTERN` and `--color`; unsupported flags defer the whole
/// operation to the external command before any I/O.
fn options(args: &[String], syntax: Syntax) -> Option<Options<'_>> {
    let allowed = match syntax {
        Syntax::Short(letters) => letters,
        Syntax::Grep => "ivnclqsrRFEwxhH",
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
        if matches!(syntax, Syntax::Grep) && flags == "e" {
            parsed.patterns.push(rest.next()?);
        } else if !(matches!(syntax, Syntax::Grep) && flags.starts_with("-color")) {
            if !flags.chars().all(|flag| allowed.contains(flag)) {
                return None;
            }
            parsed.set.push_str(flags);
        }
    }
    Some(parsed)
}

/// Run `words` in process on `io`: its exit status, or `None` (before
/// any I/O) when it needs the external program.
pub(crate) fn run(words: &[String], cwd: &Path, io: &mut Io) -> Option<i32> {
    let (name, args) = words.split_first()?;
    let files = |allowed, command: fn(Options<'_>, &Path) -> Output| {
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
        "cat" => return text::cat(args, cwd, io),
        "head" | "tail" => return text::head_tail(name, args, cwd, io),
        "wc" => return text::wc(args, cwd, io),
        "grep" => return grep::grep(args, cwd, io),
        "ls" => files("1aA", files::ls),
        "mkdir" => files("p", files::mkdir),
        "rm" => files("rRf", files::rm),
        "rmdir" => files("", files::rmdir),
        "touch" => files("", files::touch),
        "cp" => files("rR", files::cp),
        "mv" => files("", files::mv),
        _ => None,
    }?;
    Some(out.deliver(name, io))
}

/// [`run`] on `stdin`, with its output kept.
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
