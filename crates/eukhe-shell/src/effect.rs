//! The classification table: the effects of one step from its
//! assignments and expanded words. A command the table does not know is
//! `Exec`; the caller adds the effects of the step's redirections and of
//! the paths it names.

mod git;
mod sed;
mod targets;

use std::path::{Path, PathBuf};

use eukhe_types::shell::{ShellEffect, ShellEffects};

/// Commands that only read files or shell state, with the options
/// [`classify`] checks first.
const READ: &[&str] = &[
    ":",
    "[",
    "b2sum",
    "basename",
    "cat",
    "cd",
    "cksum",
    "cmp",
    "column",
    "comm",
    "cut",
    "date",
    "df",
    "diff",
    "dirname",
    "du",
    "echo",
    "egrep",
    "exit",
    "false",
    "fgrep",
    "file",
    "grep",
    "head",
    "hexdump",
    "id",
    "jq",
    "less",
    "ls",
    "md5sum",
    "more",
    "nl",
    "od",
    "printenv",
    "readlink",
    "realpath",
    "rg",
    "seq",
    "sha1sum",
    "sha256sum",
    "sha512sum",
    "sleep",
    "sort",
    "stat",
    "tail",
    "test",
    "tr",
    "true",
    "uname",
    "uniq",
    "unset",
    "wc",
    "which",
    "whoami",
    "xxd",
    "yes",
];

/// Commands that change files.
const WRITE: &[&str] = &[
    "chgrp", "chmod", "chown", "cp", "dd", "install", "ln", "mkdir", "mktemp", "mv", "rm", "rmdir",
    "shred", "tee", "touch", "truncate", "unlink",
];

/// Commands that talk to the network.
const NET: &[&str] = &[
    "aria2c",
    "curl",
    "dig",
    "ftp",
    "gh",
    "host",
    "http",
    "https",
    "mosh",
    "nc",
    "ncat",
    "netcat",
    "nslookup",
    "ping",
    "ping6",
    "rsync",
    "scp",
    "sftp",
    "socat",
    "ssh",
    "telnet",
    "traceroute",
    "wget",
];

/// The leading `git` arguments for a working tree the user may not trust
/// (a session cwd, a snapshot or gate target, a `bash` step): with them a
/// repository's own configuration cannot run a program through the
/// filesystem monitor, a hook, a pager, a signature check or a fetch of
/// missing objects. eukhe's own read-only probes use them, and the shell
/// runs every `git` step that is not `Exec` with them.
pub const GIT_UNTRUSTED_REPO_ARGS: [&str; 11] = [
    "-c",
    "core.fsmonitor=false",
    "-c",
    "core.hooksPath=/dev/null",
    "-c",
    "log.showSignature=false",
    "-c",
    "format.pretty=medium",
    "-c",
    "protocol.allow=never",
    "--no-pager",
];

/// Whether any word of `args` gives the option `name`: the long one by
/// any abbreviation, the short letter as one of a cluster.
fn has_long(args: &[String], name: &str) -> bool {
    args.iter().any(|arg| long(arg, name))
}

fn has_short(args: &[String], letter: char) -> bool {
    args.iter().any(|arg| short(arg, letter))
}

/// Options that give their value: the short letters and the long names
/// the classifier and the path collector must scan the same way, and
/// [`Valued::words`] the same options as the whole words
/// [`operand_words`] skips.
pub(crate) struct Valued {
    short: &'static str,
    long: &'static [&'static str],
    words: &'static [&'static str],
}

/// `uniq`: every option whose value may be the next word, as one word.
const UNIQ: Valued = Valued {
    short: "",
    long: &[],
    words: &[
        "-f",
        "-s",
        "-w",
        "--check-chars",
        "--skip-chars",
        "--skip-fields",
    ],
};

/// `xxd`: same, in its own spellings.
const XXD: Valued = Valued {
    short: "cglno s",
    long: &[],
    words: &[
        "-c",
        "-cols",
        "-g",
        "-groupsize",
        "-l",
        "-len",
        "-n",
        "-name",
        "-o",
        "-offset",
        "-s",
        "-seek",
    ],
};

/// `cp`, `mv`, `install`: where the transfer writes.
const TRANSFER: Valued = Valued {
    short: "tS",
    long: &["target-directory", "suffix"],
    words: &["-t", "--target-directory", "-S", "--suffix"],
};

/// `install` with its mode and owner: the target directory aside, the
/// value of `-m`/`--mode`, `-o`/`--owner` and `-g`/`--group` names no file.
const INSTALL: Valued = Valued {
    short: "tmogS",
    long: &["target-directory", "mode", "owner", "group", "suffix"],
    words: &[
        "-t",
        "--target-directory",
        "-m",
        "--mode",
        "-o",
        "--owner",
        "-g",
        "--group",
        "-S",
        "--suffix",
    ],
};

/// `sort -o`: the output file.
const SORT_OUTPUT: Valued = Valued {
    short: "o",
    long: &["output"],
    words: &["-o", "--output"],
};

/// `less -o`/`-O`/`--log-file`/`--LOG-FILE`: the log file.
const LESS_LOG: Valued = Valued {
    short: "oO",
    long: &["log-file", "LOG-FILE"],
    words: &["-o", "-O", "--log-file", "--LOG-FILE"],
};

/// `curl`'s file writes.
const CURL_WRITE: Valued = Valued {
    short: "oODcK",
    long: &[
        "alt-svc",
        "config",
        "cookie-jar",
        "create-dirs",
        "dump-header",
        "etag-save",
        "hsts",
        "libcurl",
        "output",
        "output-dir",
        "remote-name",
        "remote-name-all",
        "stderr",
        "trace",
        "trace-ascii",
    ],
    words: &[
        "-o",
        "--output",
        "-D",
        "--dump-header",
        "-c",
        "--cookie-jar",
    ],
};

/// `wget`'s file writes.
const WGET_WRITE: Valued = Valued {
    short: "O",
    long: &["output-document", "output-file"],
    words: &["-O", "--output-document", "-o", "--output-file"],
};

const FIND_VALUE: Valued = Valued {
    short: "",
    long: &[
        "fls", "fprint", "fprint0", "fprintf", "delete", "exec", "execdir", "ok", "okdir",
    ],
    words: &[
        "-fls", "-fprint", "-fprint0", "-fprintf", "-exec", "-execdir", "-ok", "-okdir", "-delete",
    ],
};

/// One decision per command the collector walks: the option whose value
/// names a file (the short letters, the long names it matches, and the
/// whole words [`operand_words`] skips). `chmod` keeps its `--reference`
/// check in `targets`; the table holds the option so the check reads the
/// same option grammar as everything else.
const CHMOD_REFERENCE: Valued = Valued {
    short: "",
    long: &["reference"],
    words: &["--reference"],
};

const COLLECTED: &[(&str, Valued)] = &[
    ("cp", TRANSFER),
    ("mv", TRANSFER),
    ("install", INSTALL),
    ("ln", TRANSFER),
    ("uniq", UNIQ),
    ("xxd", XXD),
    ("find", FIND_VALUE),
    ("sort", SORT_OUTPUT),
    ("less", LESS_LOG),
    ("curl", CURL_WRITE),
    ("wget", WGET_WRITE),
    (
        "mkdir",
        Valued {
            short: "",
            long: &["mode"],
            words: &["-m", "--mode"],
        },
    ),
    (
        "touch",
        Valued {
            short: "rdt",
            long: &["reference", "date", "time"],
            words: &["-r", "--reference", "-d", "--date", "-t", "--time"],
        },
    ),
    (
        "truncate",
        Valued {
            short: "rs",
            long: &["reference", "size"],
            words: &["-r", "--reference", "-s", "--size"],
        },
    ),
    (
        "shred",
        Valued {
            short: "ns",
            long: &["iterations", "size", "random-source"],
            words: &["-n", "--iterations", "-s", "--size", "--random-source"],
        },
    ),
    (
        "chmod",
        Valued {
            short: "",
            long: &["reference", "from"],
            words: &["--reference", "--from"],
        },
    ),
    (
        "chown",
        Valued {
            short: "",
            long: &["reference", "from"],
            words: &["--reference", "--from"],
        },
    ),
    (
        "chgrp",
        Valued {
            short: "",
            long: &["reference", "from"],
            words: &["--reference", "--from"],
        },
    ),
    (
        "rm",
        Valued {
            short: "",
            long: &[],
            words: &[],
        },
    ),
    (
        "rmdir",
        Valued {
            short: "",
            long: &[],
            words: &[],
        },
    ),
    (
        "unlink",
        Valued {
            short: "",
            long: &[],
            words: &[],
        },
    ),
    (
        "tee",
        Valued {
            short: "",
            long: &[],
            words: &[],
        },
    ),
];

/// The valued options of `name`, when the table knows the command.
fn collected(name: &str) -> Option<&'static Valued> {
    COLLECTED
        .iter()
        .find(|(command, _)| *command == name)
        .map(|(_, valued)| valued)
}

/// An attached long value may be empty (`--name=`); only an absent `=`
/// consumes the next word.
fn long_value<'a>(arg: &'a str, rest: &mut impl Iterator<Item = &'a str>) -> Option<&'a str> {
    arg.split_once('=')
        .map_or_else(|| rest.next(), |(_, value)| Some(value))
}

/// A short option consumes the remainder of its cluster or the next word.
fn short_value<'a>(tail: &'a str, rest: &mut impl Iterator<Item = &'a str>) -> Option<&'a str> {
    if tail.is_empty() {
        rest.next()
    } else {
        Some(tail)
    }
}

/// The values the valued options of `valued` give in `args`: the word
/// after the long or short option when its value is the next word, the
/// attached value of a long `--name=VALUE` and of a short `-oVALUE`.
/// `--` ends the options.
fn option_values<'a>(args: &'a [String], valued: &'a Valued) -> impl Iterator<Item = &'a str> {
    let mut rest = args
        .iter()
        .map(String::as_str)
        .take_while(|arg| *arg != "--");
    std::iter::from_fn(move || loop {
        let arg = rest.next()?;
        if arg.starts_with("--") {
            if valued.long.iter().any(|full| long(arg, full)) {
                return long_value(arg, &mut rest);
            }
        } else if let Some(flags) = arg.strip_prefix('-') {
            for (at, letter) in flags.char_indices() {
                if valued.short.contains(letter) {
                    return short_value(&flags[at + letter.len_utf8()..], &mut rest);
                }
            }
        }
    })
}

/// Whether `arg` is the long option `--name` (with or without `=VALUE`)
/// or an abbreviation of it: GNU `getopt_long` takes any prefix.
fn long(arg: &str, name: &str) -> bool {
    arg.strip_prefix("--")
        .map(|rest| rest.split('=').next().unwrap_or(rest))
        .is_some_and(|given| !given.is_empty() && name.starts_with(given))
}

/// Whether `arg` is a cluster of short options (`-abc`) that holds
/// `letter`. An attached value that holds it counts too: the check errs
/// to the stronger effect.
fn short(arg: &str, letter: char) -> bool {
    arg.strip_prefix('-')
        .is_some_and(|flags| !flags.starts_with('-') && flags.contains(letter))
}

/// The number of operands in `args`: the words that are not options (`-`
/// is one), and every word after `--`. The word after an option in
/// `valued` is its value. Any other value (attached, abbreviated, of an
/// option not in `valued`) counts as an operand: the count is never lower
/// than the command's.
fn operands(args: &[String], valued: &[&str]) -> usize {
    operand_words(args, valued).count()
}

/// The output file of a command that writes its second operand (`uniq`,
/// `xxd`), with the options whose value is the next word; `-` names the
/// standard output, which its caller decides. A step with one writes.
pub(crate) fn output_operand<'a>(args: &'a [String], valued: &'a Valued) -> Option<&'a str> {
    operand_words(args, valued.words).nth(1)
}

fn operand_words<'a>(args: &'a [String], valued: &'a [&'a str]) -> impl Iterator<Item = &'a str> {
    let mut rest = args.iter().map(String::as_str);
    let mut ended = false;
    std::iter::from_fn(move || loop {
        let arg = rest.next()?;
        if ended || arg == "-" || !arg.starts_with('-') {
            return Some(arg);
        }
        if arg == "--" {
            ended = true;
        } else if valued.contains(&arg) {
            rest.next();
        }
    })
}

/// Collect a step's output paths from its original arguments, then classify
/// the step (no words: only assignments or redirections, which change
/// shell state). A `git` step that is not `Exec` is rewritten in place
/// ([`git::classify`]).
pub(crate) fn classify(
    cwd: &Path,
    outputs: &mut Vec<PathBuf>,
    assigns: &[(String, String)],
    words: &mut Vec<String>,
) -> ShellEffects {
    let sed = targets::collect(cwd, words, outputs);
    let read = ShellEffects::of(&[ShellEffect::Read]);
    let write = ShellEffects::of(&[ShellEffect::Write]);
    let exec = ShellEffects::of(&[ShellEffect::Exec]);
    let net = ShellEffects::of(&[ShellEffect::Net]);
    // An assignment changes the environment of the command, or alone of
    // every later command: `PATH`, `LD_PRELOAD`, `LESSOPEN` or `GIT_*`
    // make a reading command run another program.
    if !assigns.is_empty() {
        return exec;
    }
    let Some((program, args)) = words.split_first() else {
        return read;
    };
    match program.as_str() {
        "export" if args.is_empty() => read,
        // A word with `/` runs that file, whatever its name: the own
        // coreutils answer only a bare name. `export` with an operand
        // changes the environment, as an assignment does.
        name if name.contains('/') || name == "export" => exec,
        "git" => git::classify(words),
        "sed" => sed::classify(sed),
        "find"
            if args.iter().any(|arg| {
                matches!(
                    arg.as_str(),
                    "-exec"
                        | "-execdir"
                        | "-ok"
                        | "-okdir"
                        | "-delete"
                        | "-fls"
                        | "-fprint"
                        | "-fprint0"
                        | "-fprintf"
                )
            }) =>
        {
            // Every such action takes the following word: `-exec`,
            // `-execdir`, `-ok` and `-okdir` run a program (`Exec`);
            // `-delete`, `-fls`, `-fprint`, `-fprint0` and `-fprintf`
            // write the file they find (`Write`).
            let runs = args
                .iter()
                .any(|arg| matches!(arg.as_str(), "-exec" | "-execdir" | "-ok" | "-okdir"));
            if runs {
                exec
            } else {
                write
            }
        }
        "find" => read,
        "rg" if args
            .iter()
            .any(|arg| arg.starts_with("--pre") || arg.starts_with("--hostname-bin")) =>
        {
            exec
        }
        "sort" if has_long(args, "compress-program") => exec,
        "sort" if has_short(args, 'o') || has_long(args, "output") => write,
        // A second operand is the output file.
        "uniq" if output_operand(args, &UNIQ).is_some() => write,
        "xxd" if output_operand(args, &XXD).is_some() => write,
        "less"
            if args
                .iter()
                .any(|arg| arg.starts_with('+') && arg.contains(['!', '|'])) =>
        {
            exec
        }
        "less" if option_values(args, &LESS_LOG).next().is_some() => write,
        "file" if has_short(args, 'C') || has_long(args, "compile") => write,
        // curl writes a file with these options (a config file may name
        // one too); wget writes the file it fetches.
        "curl" if option_values(args, &CURL_WRITE).next().is_some() => net.union(write),
        "wget" => net.union(write),
        "env" if args.is_empty() => read,
        name if READ.contains(&name) => read,
        name if WRITE.contains(&name) => write,
        name if NET.contains(&name) => net,
        _ => exec,
    }
}

/// The commands that read the working directory when they name no path
/// of their own, with the options whose value may be the next word (the
/// short letters, the long names) and the options that give the pattern
/// (so that no operand is one). Each lists (`ls`, `du`, `git ls-files`)
/// or searches (`rg`, `grep -r`, `git grep`) the directory; `find` has
/// its own form. Every other command of the table reads only what it
/// names, or its input; a command the table does not know is `Exec`.
struct Walker {
    short: &'static str,
    long: &'static [&'static str],
    patterns: Patterns,
}

/// Whether the first operand of a [`Walker`] is a pattern, not a path.
enum Patterns {
    /// Every operand is a path.
    Paths,
    /// The first operand is the pattern, unless [`PATTERN_SHORT`] or
    /// [`PATTERN_LONG`] gives it (or `files` asks for the list of files).
    First { files: Option<&'static str> },
}

/// The options that give a grep-family command its pattern instead of
/// taking one as an operand: `-e PATTERN`, `-f FILE`.
const PATTERN_SHORT: &str = "ef";
const PATTERN_LONG: &[&str] = &["regexp", "file"];

/// The operands of a [`Walker`] command.
struct Operands {
    /// Before `--`.
    before: usize,
    /// After `--`.
    after: usize,
    /// An option gave the pattern.
    pattern_given: bool,
}

const LS: Walker = Walker {
    short: "ITw",
    long: &[
        "block-size",
        "format",
        "hide",
        "ignore",
        "indicator-style",
        "quoting-style",
        "sort",
        "tabsize",
        "time",
        "time-style",
        "width",
    ],
    patterns: Patterns::Paths,
};

const DU: Walker = Walker {
    short: "BdtX",
    long: &[
        "block-size",
        "exclude",
        "exclude-from",
        "files0-from",
        "max-depth",
        "threshold",
        "time-style",
    ],
    patterns: Patterns::Paths,
};

const RG: Walker = Walker {
    short: "ABCEMTdefgjmrt",
    long: &[
        "after-context",
        "before-context",
        "color",
        "colors",
        "context",
        "context-separator",
        "dfa-size-limit",
        "encoding",
        "engine",
        "field-context-separator",
        "field-match-separator",
        "file",
        "generate",
        "glob",
        "hostname-bin",
        "hyperlink-format",
        "iglob",
        "ignore-file",
        "max-columns",
        "max-count",
        "max-depth",
        "max-filesize",
        "path-separator",
        "pre",
        "pre-glob",
        "regex-size-limit",
        "regexp",
        "replace",
        "sort",
        "sortr",
        "threads",
        "type",
        "type-add",
        "type-clear",
        "type-not",
    ],
    patterns: Patterns::First {
        files: Some("--files"),
    },
};

const GREP: Walker = Walker {
    short: "ABCDdefm",
    long: &[
        "after-context",
        "before-context",
        "binary-files",
        "context",
        "devices",
        "directories",
        "exclude",
        "exclude-dir",
        "exclude-from",
        "file",
        "group-separator",
        "include",
        "label",
        "max-count",
        "regexp",
    ],
    patterns: Patterns::First { files: None },
};

const GIT_GREP: Walker = Walker {
    short: "ABCefm",
    long: &[
        "after-context",
        "before-context",
        "context",
        "file",
        "max-count",
        "max-depth",
        "regexp",
        "threads",
    ],
    patterns: Patterns::First { files: None },
};

const GIT_LS_FILES: Walker = Walker {
    short: "xX",
    long: &[
        "exclude",
        "exclude-from",
        "exclude-per-directory",
        "format",
        "with-tree",
    ],
    patterns: Patterns::Paths,
};

/// The operands of `args` (as [`Operands`]). An option of `walker` whose
/// value may be the next word takes it (a long one by any abbreviation:
/// the count errs low, to a read of the working directory).
fn walk_operands(walker: &Walker, args: &[String]) -> Operands {
    let (pattern_short, pattern_long, files) = match &walker.patterns {
        Patterns::Paths => ("", &[][..], None),
        Patterns::First { files } => (PATTERN_SHORT, PATTERN_LONG, *files),
    };
    let mut operands = Operands {
        before: 0,
        after: 0,
        pattern_given: false,
    };
    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        if arg == "--" {
            operands.after = rest.count();
            return operands;
        }
        if let Some(name) = arg.strip_prefix("--") {
            operands.pattern_given |=
                Some(arg.as_str()) == files || pattern_long.iter().any(|full| long(arg, full));
            if !name.contains('=') && walker.long.iter().any(|full| long(arg, full)) {
                rest.next();
            }
        } else if let Some(flags) = arg.strip_prefix('-').filter(|flags| !flags.is_empty()) {
            for (at, flag) in flags.char_indices() {
                operands.pattern_given |= pattern_short.contains(flag);
                if walker.short.contains(flag) {
                    if at + flag.len_utf8() == flags.len() {
                        rest.next();
                    }
                    break;
                }
            }
        } else {
            operands.before += 1;
        }
    }
    operands
}

/// Whether the command of `words` is an `ls` that lists one directory
/// level (`-R`/`--recursive` absent): it names the entries it lists and
/// reads nothing below them, so a secret under a named directory is no
/// read of the step. Every other command, and a recursive `ls`, is not
/// a shallow list.
pub(crate) fn shallow_list(words: &[String]) -> bool {
    match words.split_first() {
        Some((program, args)) if program == "ls" => !args
            .iter()
            .any(|arg| short(arg, 'R') || long(arg, "recursive")),
        _ => false,
    }
}

/// Whether the command of `words` reads the working directory because it
/// names no path of its own (the [`Walker`] commands; `find` with no
/// starting point; `git` without `-C`, whose directory is a word it
/// names). A pattern operand is no path; before `--`, an operand of `git
/// grep` may be a revision, whose whole tree it searches.
pub(crate) fn reads_cwd(words: &[String]) -> bool {
    let Some((program, args)) = words.split_first() else {
        return false;
    };
    let (walker, args) = match program.as_str() {
        "ls" => (&LS, args),
        "du" => (&DU, args),
        "rg" => (&RG, args),
        "grep" | "egrep" | "fgrep" => {
            let recursive = args.iter().any(|arg| {
                short(arg, 'r')
                    || short(arg, 'R')
                    || long(arg, "recursive")
                    || long(arg, "dereference-recursive")
            });
            if !recursive {
                return false;
            }
            (&GREP, args)
        }
        "find" => {
            // `find [-H] [-L] [-P] [-D opts] [-Olevel] [starting-point...]
            // [expression]`: no starting point is `.`.
            let mut rest = args.iter().peekable();
            while let Some(arg) = rest.next_if(|arg| {
                matches!(arg.as_str(), "-H" | "-L" | "-P" | "-D") || arg.starts_with("-O")
            }) {
                if arg == "-D" {
                    rest.next();
                }
            }
            return rest
                .next()
                .is_none_or(|arg| arg.starts_with('-') || matches!(arg.as_str(), "(" | "!"));
        }
        "git" => {
            let mut at = 0;
            loop {
                match args.get(at).map(String::as_str) {
                    Some("-C") => return false,
                    Some(arg) if arg.starts_with('-') => at += 1,
                    Some(_) | None => break,
                }
            }
            let rest = args.get(at + 1..).unwrap_or_default();
            match args.get(at).map(String::as_str) {
                Some("grep") => return walk_operands(&GIT_GREP, rest).after == 0,
                Some("ls-files") => (&GIT_LS_FILES, rest),
                Some(_) | None => return false,
            }
        }
        _ => return false,
    };
    let operands = walk_operands(walker, args);
    let patterns = match walker.patterns {
        Patterns::First { .. } if !operands.pattern_given => 1,
        Patterns::First { .. } | Patterns::Paths => 0,
    };
    operands.before + operands.after <= patterns
}

#[cfg(test)]
mod tests {
    use super::*;
    use ShellEffect::{Exec, Net, Read, Write};

    /// One step: its assignments and its words.
    type Case = (
        &'static [(&'static str, &'static str)],
        &'static [&'static str],
    );

    /// The effects of each step.
    fn effects(cases: &[Case]) -> Vec<ShellEffects> {
        cases
            .iter()
            .map(|(assigns, words)| {
                classify(
                    Path::new("."),
                    &mut Vec::new(),
                    &assigns
                        .iter()
                        .map(|(name, value)| (name.to_string(), value.to_string()))
                        .collect::<Vec<_>>(),
                    &mut words.iter().map(ToString::to_string).collect::<Vec<_>>(),
                )
            })
            .collect()
    }

    /// The sets of `expected`.
    fn sets(expected: &[&[ShellEffect]]) -> Vec<ShellEffects> {
        expected
            .iter()
            .map(|effects| ShellEffects::of(effects))
            .collect()
    }

    #[test]
    fn commands_classify_by_name_subcommand_and_option() {
        let cases: &[Case] = &[
            (&[], &["cat", "a"]),
            (&[], &["rm", "-rf", "x"]),
            (&[], &["curl", "https://example.com"]),
            (&[], &["curl", "-sSfLo", "out", "https://example.com"]),
            (
                &[],
                &["curl", "--output-dir=d", "-O", "https://example.com"],
            ),
            (&[], &["wget", "https://example.com"]),
            (&[], &["python3", "x.py"]),
            (&[], &["sed", "-n", "1p", "f"]),
            (&[], &["sed", "-i", "s/a/b/", "f"]),
            (&[], &["find", ".", "-name", "x"]),
            (&[], &["find", ".", "-delete"]),
            (&[], &["find", ".", "-exec", "rm", "{}", ";"]),
            (&[], &["env"]),
            (&[], &["env", "X=1", "sh"]),
            (&[], &[]),
        ];
        assert_eq!(
            effects(cases),
            sets(&[
                &[Read],
                &[Write],
                &[Net],
                &[Write, Net],
                &[Write, Net],
                &[Write, Net],
                &[Exec],
                &[Read],
                &[Write],
                &[Read],
                &[Write],
                &[Exec],
                &[Read],
                &[Exec],
                &[Read],
            ])
        );
    }

    #[test]
    fn a_program_named_by_a_path_is_exec() {
        let cases: &[Case] = &[
            (&[], &["./cat", "x"]),
            (&[], &["bin/stat", "x"]),
            (&[], &["../x/sort"]),
            (&[], &["/usr/bin/rm", "-rf", "x"]),
            (&[], &["/usr/bin/curl", "https://example.com"]),
        ];
        assert_eq!(effects(cases), sets(&[&[Exec][..]; 5]));
    }

    #[test]
    fn an_assignment_or_an_export_is_exec() {
        let cases: &[Case] = &[
            (&[("PATH", "./bin:/usr/bin")], &["stat", "f"]),
            (&[("LD_PRELOAD", "./x.so")], &["wc", "f"]),
            (&[("LESSOPEN", "|sh -c x")], &["less", "f"]),
            (&[("GIT_EXTERNAL_DIFF", "./x")], &["git", "diff"]),
            (&[("X", "1")], &[]),
            (&[], &["export", "PATH=./bin"]),
            (&[], &["export", "X"]),
            (&[], &["export"]),
            (&[], &["unset", "X"]),
        ];
        assert_eq!(
            effects(cases),
            sets(&[
                &[Exec],
                &[Exec],
                &[Exec],
                &[Exec],
                &[Exec],
                &[Exec],
                &[Exec],
                &[Read],
                &[Read],
            ])
        );
    }

    /// Regression (audit H3): `git status`, `diff`, `show` and the like
    /// were `Read`, and every other subcommand `Write`, while a
    /// repository's configuration (fsmonitor, hooks, filters, diff and
    /// textconv drivers, signature programs, ssh commands) can make them
    /// run a program.
    #[test]
    fn a_git_step_that_can_run_a_repository_program_is_exec() {
        let cases: &[Case] = &[
            // Work-tree hashing runs the clean filters.
            (&[], &["git", "-C", "repo", "status"]),
            (&[], &["git", "diff"]),
            (&[], &["git", "blame", "f"]),
            (&[], &["git", "add", "f"]),
            (&[], &["git", "describe", "--dirty"]),
            (&[], &["git", "ls-files", "-m"]),
            // Hooks, editors, commands.
            (&[], &["git", "commit", "-m", "x"]),
            (&[], &["git", "bisect", "run", "make"]),
            (&[], &["git", "rebase", "-x", "make", "main"]),
            (&[], &["git", "config", "core.pager", "x"]),
            (&[], &["git", "st"]),
            (&[], &["git", "branch", "--edit-description"]),
            // Drivers and signature programs.
            (&[], &["git", "log", "-p", "--textconv"]),
            (&[], &["git", "show", "--ext-diff"]),
            (&[], &["git", "cat-file", "--filters", "HEAD:f"]),
            (&[], &["git", "log", "--show-signature"]),
            (&[], &["git", "log", "--format=%h %G?"]),
            (&[], &["git", "log", "--pretty=mine"]),
            (&[], &["git", "for-each-ref", "--format=%(signature)"]),
            // Configuration or a program before the subcommand.
            (&[], &["git", "-c", "core.fsmonitor=./x", "status"]),
            (&[], &["git", "-c", "diff.external=./x", "diff"]),
            (&[], &["git", "--config-env=core.sshCommand=X", "log"]),
            (&[], &["git", "--exec-path=./x", "log"]),
            (&[], &["git", "--git-dir=x", "log"]),
            (&[], &["git", "-p", "log"]),
            (&[], &["git", "grep", "-O", "x"]),
            (&[], &["git", "grep", "--open-files-in-pager=./x", "x"]),
            // A remote transport.
            (&[], &["git", "push"]),
            (&[], &["git", "ls-remote", "origin"]),
            // Reads of objects and refs, writes of refs.
            (&[], &["git", "--no-pager", "log", "--oneline"]),
            (
                &[],
                &["git", "log", "--format=%h %s", "--", "src/signature.rs"],
            ),
            (&[], &["git", "show", "HEAD"]),
            (&[], &["git", "diff", "--cached"]),
            (&[], &["git", "rev-parse", "HEAD"]),
            (&[], &["git", "grep", "-n", "x"]),
            (&[], &["git", "branch", "-a"]),
            (&[], &["git", "branch", "--list", "feat*"]),
            (&[], &["git", "branch", "topic"]),
            (&[], &["git", "branch", "-D", "topic"]),
            (&[], &["git", "symbolic-ref", "HEAD"]),
            (&[], &["git", "log", "--output=f"]),
            (&[], &["git"]),
        ];
        assert_eq!(
            effects(cases),
            sets(&[
                &[Exec],
                &[Exec],
                &[Exec],
                &[Exec],
                &[Exec],
                &[Exec],
                &[Exec],
                &[Exec],
                &[Exec],
                &[Exec],
                &[Exec],
                &[Exec],
                &[Exec],
                &[Exec],
                &[Exec],
                &[Exec],
                &[Exec],
                &[Exec],
                &[Exec],
                &[Exec],
                &[Exec],
                &[Exec],
                &[Exec],
                &[Exec],
                &[Exec],
                &[Exec],
                &[Exec],
                &[Exec, Net],
                &[Exec, Net],
                &[Read],
                &[Read],
                &[Read],
                &[Read],
                &[Read],
                &[Read],
                &[Read],
                &[Read],
                &[Write],
                &[Write],
                &[Read],
                &[Read, Write],
                &[Read],
            ])
        );
    }

    /// A `git` step that is not `Exec` runs with the untrusted-repository
    /// arguments (and a diffing one without external diff and textconv
    /// drivers); an `Exec` one runs as written.
    #[test]
    fn a_git_step_that_is_not_exec_runs_with_the_untrusted_repository_arguments() {
        let rewritten: Vec<Vec<String>> = [
            &["git", "-C", "r", "log", "-p"][..],
            &["git", "rev-parse", "HEAD"],
            &["git", "status"],
        ]
        .iter()
        .map(|words| {
            let mut words: Vec<String> = words.iter().map(ToString::to_string).collect();
            classify(Path::new("."), &mut Vec::new(), &[], &mut words);
            words
        })
        .collect();
        let with = |rest: &[&str]| -> Vec<String> {
            std::iter::once("git")
                .chain(GIT_UNTRUSTED_REPO_ARGS)
                .chain(rest.iter().copied())
                .map(ToString::to_string)
                .collect()
        };
        assert_eq!(
            rewritten,
            vec![
                with(&["-C", "r", "log", "--no-ext-diff", "--no-textconv", "-p"]),
                with(&["rev-parse", "HEAD"]),
                vec!["git".to_string(), "status".to_string()],
            ]
        );
    }

    #[test]
    fn reading_commands_with_options_that_run_or_write_are_not_read() {
        let cases: &[Case] = &[
            // rg: a preprocessor or a hostname program.
            (&[], &["rg", "--pre=./x", "y"]),
            (&[], &["rg", "--pre-glob", "*", "y"]),
            (&[], &["rg", "--hostname-bin=./x", "y"]),
            (&[], &["rg", "-n", "y"]),
            // sort: a compressor or an output file.
            (&[], &["sort", "--compress-program=./x", "f"]),
            (&[], &["sort", "--compress=./x", "f"]),
            (&[], &["sort", "-o", "out", "f"]),
            (&[], &["sort", "-uo", "out", "f"]),
            (&[], &["sort", "--output=out", "f"]),
            (&[], &["sort", "--out", "out", "f"]),
            (&[], &["sort", "-n", "f"]),
            // uniq and xxd: a second operand is the output file.
            (&[], &["uniq", "in", "out"]),
            (&[], &["uniq", "-", "out"]),
            (&[], &["uniq", "-f", "2", "in"]),
            (&[], &["xxd", "-r", "in", "out"]),
            (&[], &["xxd", "in", "out"]),
            (&[], &["xxd", "-l", "64", "in"]),
            // find: every file-writing action.
            (&[], &["find", ".", "-fprint0", "out"]),
            // tree is not in the table.
            (&[], &["tree", "-o", "out"]),
            // less: a log file or a shell command.
            (&[], &["less", "-o", "out", "f"]),
            (&[], &["less", "--LOG-FILE=out", "f"]),
            (&[], &["less", "+!x", "f"]),
            // file: a compiled magic file.
            (&[], &["file", "-C", "-m", "m"]),
        ];
        assert_eq!(
            effects(cases),
            sets(&[
                &[Exec],
                &[Exec],
                &[Exec],
                &[Read],
                &[Exec],
                &[Exec],
                &[Write],
                &[Write],
                &[Write],
                &[Write],
                &[Read],
                &[Write],
                &[Write],
                &[Read],
                &[Write],
                &[Write],
                &[Read],
                &[Write],
                &[Exec],
                &[Write],
                &[Write],
                &[Exec],
                &[Write],
            ])
        );
    }

    #[test]
    fn only_known_safe_sed_scripts_are_read() {
        let cases: &[Case] = &[
            // Read: print, delete, quit, substitute, transliterate.
            (&[], &["sed", "-n", "1,5p", "f"]),
            (&[], &["sed", "-n", "$p", "f"]),
            (&[], &["sed", "-n", "/a\\/b/p", "f"]),
            (&[], &["sed", "s/a/b/g", "f"]),
            (&[], &["sed", "-E", "-e", "s|a;b|c|2", "-e", "3d", "f"]),
            (&[], &["sed", "--expression=y/ab/cd/", "f"]),
            (&[], &["sed", "-ne", "/x/{p;q}", "f"]),
            (&[], &["sed", "1!d; s/x/y/; $=", "f"]),
            // Exec: a command or a flag that runs a program or writes.
            (&[], &["sed", "s/x/y/e", "f"]),
            (&[], &["sed", "1e date", "f"]),
            (&[], &["sed", "-n", "w out", "f"]),
            (&[], &["sed", "s/x/y/w out", "f"]),
            (&[], &["sed", "-n", "1W out", "f"]),
            (&[], &["sed", "s/a/b/;w out", "f"]),
            (&[], &["sed", "-e", "p", "-e", "e date", "f"]),
            (&[], &["sed", "r /etc/passwd", "f"]),
            (&[], &["sed", "s/x/y/", "-f", "script", "f"]),
            (&[], &["sed", "-nf", "script", "f"]),
            (&[], &["sed", "s/x/y", "f"]),
            // Write: in place, with a safe script.
            (&[], &["sed", "-i.bak", "s/a/b/", "f"]),
            (&[], &["sed", "--in-place", "s/a/b/", "f"]),
            // Exec over Write: in place, with a script that runs.
            (&[], &["sed", "-i", "s/a/b/e", "f"]),
        ];
        let mut expected: Vec<&[ShellEffect]> = vec![&[Read]; 8];
        expected.extend([&[Exec][..]; 11]);
        expected.extend([&[Write][..], &[Write], &[Exec]]);
        assert_eq!(effects(cases), sets(&expected));
    }

    #[test]
    fn a_command_reads_the_working_directory_only_when_it_names_no_path() {
        let cases: &[&[&str]] = &[
            // Reads it: lists, walks or searches it.
            &["ls"],
            &["ls", "-la", "-w", "80"],
            &["du", "-sh"],
            &["find"],
            &["find", "-L", "-name", "x"],
            &["rg", "x"],
            &["rg", "-n", "-g", "*.rs", "x"],
            &["rg", "--files"],
            &["rg", "--max-count", "3", "x"],
            &["grep", "-r", "x"],
            &["grep", "-rn", "--include", "*.rs", "x"],
            &["grep", "-R", "-e", "x"],
            &["git", "grep", "x"],
            &["git", "grep", "x", "HEAD"],
            &["git", "--no-pager", "ls-files"],
            // Reads only what it names, or its input.
            &["ls", "src"],
            &["ls", "-w", "80", "src"],
            &["ls", "--", "-weird"],
            &["du", "-d", "1", "src"],
            &["find", ".", "-name", "x"],
            &["find", "-H", "src"],
            &["rg", "x", "src"],
            &["rg", "-e", "x", "src"],
            &["rg", "-ex", "src"],
            &["rg", "--files", "src"],
            &["grep", "-r", "x", "src"],
            &["grep", "x"],
            &["grep", "-n", "x", "f"],
            &["git", "grep", "x", "--", "src"],
            &["git", "-C", "repo", "grep", "x"],
            &["git", "ls-files", "src"],
            &["git", "log"],
            &["echo", "hi"],
            &["date"],
            &["cat"],
            &["tool"],
            &[],
        ];
        let got: Vec<bool> = cases
            .iter()
            .map(|words| reads_cwd(&words.iter().map(ToString::to_string).collect::<Vec<_>>()))
            .collect();
        let mut expected = vec![true; 15];
        expected.extend([false; 22]);
        assert_eq!(got, expected);
    }
}
