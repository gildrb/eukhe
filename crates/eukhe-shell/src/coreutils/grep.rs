//! `grep` on ripgrep's engine (`grep-regex`, `grep-searcher`), with
//! `-i -v -n -c -l -q -s -r -R -F -E -w -x -h -H` and `-e PATTERN`.
//! Without `-E` or `-F` the pattern is a basic regular expression.

use std::borrow::Cow;
use std::fmt::Write as _;
use std::io::Write as _;
use std::path::{Path, PathBuf};

use grep_regex::RegexMatcherBuilder;
use grep_searcher::sinks::Lossy;
use grep_searcher::SearcherBuilder;

use super::{broken, message, operands_or, options, reason, Io, Options, Syntax};

/// A basic regular expression as the engine's syntax: `\(`, `\)`, `\{`,
/// `\}`, `\|`, `\+`, `\?` are the operators, their bare forms literals;
/// `\<` and `\>` are word boundaries; a leading `*` is literal.
fn basic(pattern: &str) -> String {
    const OPERATORS: &str = "(){}|+?";
    let mut out = String::with_capacity(pattern.len());
    let mut chars = pattern.chars();
    let mut start = true;
    while let Some(c) = chars.next() {
        match c {
            '\\' => match chars.next().unwrap_or('\\') {
                op if OPERATORS.contains(op) => out.push(op),
                '<' | '>' => out.push_str("\\b"),
                other => {
                    out.push('\\');
                    out.push(other);
                }
            },
            c if OPERATORS.contains(c) || (start && c == '*') => {
                out.push('\\');
                out.push(c);
            }
            c => out.push(c),
        }
        start = c == '^' && out.len() == 1;
    }
    out
}

/// Every file under `path`, in name order.
fn walk(path: PathBuf, visit: &mut impl FnMut(PathBuf)) {
    let entries = path.is_dir().then(|| std::fs::read_dir(&path));
    if let Some(Ok(entries)) = entries {
        let mut children: Vec<PathBuf> = entries.filter_map(Result::ok).map(|e| e.path()).collect();
        children.sort();
        for child in children {
            walk(child, visit);
        }
    } else {
        visit(path);
    }
}

#[allow(clippy::too_many_lines)] // Option parsing, matching and the output modes of one command.
pub(super) fn grep(args: &[String], cwd: &Path, io: &mut Io) -> Option<i32> {
    let Options {
        set,
        mut patterns,
        operands,
    } = options(args, Syntax::Grep)?;
    let mut operands = operands.as_slice();
    if patterns.is_empty() {
        let (first, rest) = operands.split_first()?;
        patterns.push(*first);
        operands = rest;
    }
    let Io {
        stdin,
        stdout,
        stderr,
    } = io;
    let has = |flag: char| set.contains(flag);
    let recursive = set.contains(['r', 'R']);
    let pattern = if set.contains(['F', 'E']) {
        patterns.join("\n")
    } else {
        patterns
            .iter()
            .map(|p| basic(p))
            .collect::<Vec<_>>()
            .join("\n")
    };
    let matcher = match RegexMatcherBuilder::new()
        .case_insensitive(has('i'))
        .word(has('w'))
        .whole_line(has('x'))
        .fixed_strings(has('F'))
        .build(&pattern)
    {
        Ok(matcher) => matcher,
        Err(error) => {
            message(*stderr, "grep", &error.to_string());
            return Some(2);
        }
    };
    // The `Lossy` sink needs line numbers; `-n` decides whether they show.
    let mut searcher = SearcherBuilder::new()
        .line_number(true)
        .invert_match(has('v'))
        .build();
    // Discover inputs before searching: directory diagnostics precede even
    // a quiet hit. Open files only as the search reaches them. `None` is stdin.
    let mut inputs = Vec::new();
    let operands = operands_or(operands, if recursive { &["."] } else { &["-"] });
    let mut failed = false;
    let mut fail = |name: &str, error: &std::io::Error| {
        failed = true;
        if !has('s') {
            message(*stderr, "grep", &format!("{name}: {}", reason(error)));
        }
    };
    for &operand in operands {
        if operand == "-" {
            inputs.push((Cow::Borrowed("(standard input)"), None));
            continue;
        }
        let path = cwd.join(operand);
        if !path.is_dir() {
            inputs.push((Cow::Borrowed(operand), Some(path)));
        } else if recursive {
            let dotted = operand.starts_with("./") || operand == ".";
            walk(path, &mut |file| {
                let shown = file.strip_prefix(cwd).map_or_else(
                    |_| file.display().to_string(),
                    |relative| {
                        let relative = relative.to_string_lossy();
                        if dotted {
                            format!("./{}", relative.trim_start_matches("./"))
                        } else {
                            relative.into_owned()
                        }
                    },
                );
                inputs.push((Cow::Owned(shown), Some(file)));
            });
        } else {
            fail(operand, &std::io::ErrorKind::IsADirectory.into());
        }
    }
    let quiet = has('q');
    // Quiet and list stop at the first match, even with -c.
    let stop_at_first = quiet || has('l');
    let counts = has('c');
    let show_lines = !stop_at_first && !counts;
    let named = !stop_at_first && (has('H') || (!has('h') && (operands.len() > 1 || recursive)));
    let numbers = has('n');
    let mut found = false;
    let mut text = String::new();
    for (name, path) in inputs {
        // The name prefix is the same on every line and on a count.
        text.clear();
        if named {
            text.push_str(&name);
            text.push(':');
        }
        let prefix = text.len();
        let mut count = 0u64;
        // A line that could not be written ends the search.
        let mut unwritten: Option<std::io::Error> = None;
        let sink = Lossy(|number, line| {
            count += 1;
            if show_lines {
                text.truncate(prefix);
                if numbers {
                    let _ = write!(text, "{number}:");
                }
                text.push_str(line);
                if !line.ends_with('\n') {
                    text.push('\n');
                }
                if let Err(error) = stdout.write_all(text.as_bytes()) {
                    let kind = error.kind();
                    unwritten = Some(error);
                    return Err(kind.into());
                }
            }
            Ok(!stop_at_first)
        });
        let outcome = match &path {
            Some(path) => searcher.search_path(&matcher, path, sink),
            None => searcher.search_reader(&matcher, &mut **stdin, sink),
        };
        if let Some(error) = unwritten {
            return Some(broken("grep", &error, *stderr));
        }
        if let Err(error) = outcome {
            fail(&name, &error);
            continue;
        }
        let has_match = count > 0;
        found |= has_match;
        if stop_at_first {
            if !has_match {
                continue;
            }
            if quiet {
                return Some(0);
            }
            text.push_str(&name);
        } else if counts {
            let _ = write!(text, "{count}");
        } else {
            continue;
        }
        text.push('\n');
        if let Err(error) = stdout.write_all(text.as_bytes()) {
            return Some(broken("grep", &error, *stderr));
        }
    }
    Some(if failed { 2 } else { i32::from(!found) })
}

#[cfg(test)]
mod tests {
    use super::super::{captured, Output};

    fn argv(words: &[&str]) -> Vec<String> {
        words.iter().map(ToString::to_string).collect()
    }

    #[test]
    fn grep_matches_like_gnu_grep() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("d")).unwrap();
        std::fs::write(dir.path().join("d/a"), "foo(1)\nbar\nFoo\n").unwrap();
        std::fs::write(dir.path().join("d/b"), "nothing\n").unwrap();
        let cases: Vec<(&[&str], &[u8])> = vec![
            (&["grep", "-n", "foo(1)", "d/a"], b""),
            (&["grep", "-ic", "foo", "d/a", "d/b"], b""),
            (&["grep", "-r", "-l", "o", "d"], b""),
            (&["grep", "-v", "\\(ba\\)\\+"], b"bar\nbaz\nqux\n"),
            (&["grep", "-E", "-x", "ba(r|z)"], b"bar\nbaz\nqux\n"),
            (&["grep", "zzz", "d/a", "d/missing"], b""),
            (&["grep", "-o", "x"], b""),
        ];
        let got: Vec<Option<Output>> = cases
            .iter()
            .map(|(words, stdin)| captured(&argv(words), dir.path(), stdin))
            .collect();
        let ok = |text: &str| {
            Some(Output {
                stdout: text.as_bytes().to_vec(),
                ..Output::default()
            })
        };
        assert_eq!(
            got,
            vec![
                ok("1:foo(1)\n"),
                ok("d/a:2\nd/b:0\n"),
                ok("d/a\nd/b\n"),
                ok("qux\n"),
                ok("bar\nbaz\n"),
                Some(Output {
                    stderr: b"grep: d/missing: No such file or directory\n".to_vec(),
                    status: 2,
                    ..Output::default()
                }),
                None,
            ]
        );
    }
}
