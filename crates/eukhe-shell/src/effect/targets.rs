//! Paths a command mutates, not every word of a step classified `Write`.
//! In particular a redirection does not turn a command's inputs into outputs.
//! An opaque program's internal writes cannot be inferred from its arguments.

use std::path::{Path, PathBuf};

use super::{git, operand_words, output_operand, sed, UNIQ_VALUED, XXD_VALUED};

/// The values of named output options, separate or attached. `--` ends options.
fn options<'a>(args: &'a [String], names: &'a [&'a str]) -> impl Iterator<Item = &'a str> {
    let mut rest = args
        .iter()
        .map(String::as_str)
        .take_while(|arg| *arg != "--");
    std::iter::from_fn(move || loop {
        let arg = rest.next()?;
        for name in names {
            if arg == *name {
                return rest.next();
            }
            if let Some(value) = arg.strip_prefix(*name) {
                if name.len() == 2 {
                    return Some(value);
                }
                if let Some(value) = value.strip_prefix('=') {
                    return Some(value);
                }
            }
        }
    })
}

/// `cp src dir` writes `dir/src`, not `src` or the whole of `dir`.
/// A move also removes each source. A directory copied whole reserves its tree.
fn transfer(cwd: &Path, name: &str, args: &[String], outputs: &mut Vec<PathBuf>) {
    let valued: &[&str] = if name == "install" {
        &[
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
        ]
    } else {
        &["-t", "--target-directory", "-S", "--suffix"]
    };
    let mut files: Vec<_> = operand_words(args, valued)
        .filter(|s| !s.is_empty())
        .collect();
    let flag = |names: &[&str]| {
        args.iter()
            .take_while(|arg| *arg != "--")
            .any(|arg| names.contains(&arg.as_str()))
    };
    if name == "install" && flag(&["-d", "--directory"]) {
        outputs.extend(files.into_iter().map(|file| cwd.join(file)));
        return;
    }
    let dir = options(args, &["-t", "--target-directory"]).next();
    let target = dir.or_else(|| {
        if name == "ln" && files.len() == 1 {
            Some(".")
        } else {
            files.pop()
        }
    });
    let Some(target) = target.filter(|s| !s.is_empty() && !files.is_empty()) else {
        return;
    };
    let dest = cwd.join(target);
    let into = dir.is_some() || (!flag(&["-T", "--no-target-directory"]) && dest.is_dir());
    if name == "mv" {
        outputs.extend(files.iter().map(|file| cwd.join(file)));
    }
    if into {
        let parents = name == "cp" && flag(&["--parents"]);
        for file in files {
            let path = Path::new(file);
            let to = if parents {
                dest.join(file.trim_start_matches('/'))
            } else {
                path.file_name()
                    .map_or_else(|| dest.clone(), |base| dest.join(base))
            };
            outputs.push(to);
        }
    } else {
        outputs.push(dest);
    }
}

/// Broad operations from a subdirectory can still rewrite the whole worktree.
/// A linked worktree's `.git` is a file, not a directory.
fn worktree(dir: &Path) -> PathBuf {
    let dir = eukhe_types::path_policy::real_path(dir);
    for ancestor in dir.ancestors() {
        if ancestor.join(".git").exists() {
            return ancestor.to_owned();
        }
    }
    dir
}

/// Known worktree and index mutations. A revision or stash message is not
/// a path. Reserve the worktree when Git chooses the files (including
/// pathspecs whose interpretation needs the index), otherwise just the files.
fn git_targets(cwd: &Path, words: &[String], outputs: &mut Vec<PathBuf>) {
    let Some((at, _)) = git::subcommand_at(words) else {
        return;
    };
    let Some((sub, args)) = words.get(at..).and_then(<[_]>::split_first) else {
        return;
    };
    let mut dir = std::borrow::Cow::Borrowed(cwd);
    let mut global = words[1..at].iter();
    while let Some(opt) = global.next() {
        if opt == "-C" {
            if let Some(path) = global.next() {
                dir.to_mut().push(path);
            }
        } else if opt == "-c" {
            global.next();
        }
    }
    let flags = args.iter().take_while(|arg| *arg != "--");
    let has = |option: &str| flags.clone().any(|arg| arg == option);
    if has("--help") || has("-h") || has("--dry-run") {
        return;
    }
    let sub = sub.as_str();
    if matches!(sub, "clean" | "rm" | "mv" | "add")
        && flags.clone().any(|arg| {
            arg.strip_prefix('-').is_some_and(|set| {
                set.contains('n') && set.chars().all(|c| "nqvfdxXrAu".contains(c))
            })
        })
    {
        return;
    }
    let files: &[String] = match sub {
        "checkout" | "add" | "restore" | "rm" if args.is_empty() => return,
        "mv" => return transfer(&dir, "mv", args, outputs),
        "add" | "rm" | "restore" | "clean" => args,
        "checkout" | "reset" => args
            .iter()
            .position(|arg| arg == "--")
            .map_or(&[][..], |end| &args[end..]),
        "stash" => match args.split_first() {
            Some((op, rest)) if op == "push" => rest,
            Some((op, _)) if matches!(op.as_str(), "list" | "show" | "create") => return,
            Some((op, _)) if op.starts_with('-') => args,
            _ => &[],
        },
        "commit" if has("--all") || flags.clone().any(|arg| arg.starts_with("-a")) => &[],
        "switch" | "merge" | "rebase" | "pull" | "cherry-pick" | "revert" | "am" => &[],
        "diff" | "log" | "show" => {
            outputs.extend(
                options(args, &["--output"])
                    .filter(|s| !s.is_empty())
                    .map(|file| dir.join(file)),
            );
            return;
        }
        _ => return,
    };
    let valued: &[&str] = match sub {
        "restore" => &["-s", "--source", "--pathspec-from-file"],
        "clean" => &["-e", "--exclude"],
        "stash" => &["-m", "--message", "--pathspec-from-file"],
        _ => &["--pathspec-from-file"],
    };
    let start = outputs.len();
    for file in operand_words(files, valued) {
        if file.starts_with(':') || file.contains(crate::parse::is_glob_meta) {
            outputs.truncate(start);
            break;
        }
        if !file.is_empty() {
            outputs.push(dir.join(file));
        }
    }
    if outputs.len() == start {
        outputs.push(worktree(&dir));
    }
}

pub(crate) fn collect(cwd: &Path, words: &[String], outputs: &mut Vec<PathBuf>) {
    let Some((program, args)) = words.split_first() else {
        return;
    };
    let name = program.rsplit('/').next().unwrap_or_default();
    let path = |file: &str| (!file.is_empty() && file != "/dev/null").then(|| cwd.join(file));
    match name {
        "git" => git_targets(cwd, words, outputs),
        "cp" | "mv" | "ln" | "install" => transfer(cwd, name, args, outputs),
        "sed" => outputs.extend(sed::in_place_files(args).filter_map(path)),
        "dd" => outputs.extend(args.iter().filter_map(|arg| path(arg.strip_prefix("of=")?))),
        "uniq" | "xxd" => {
            let flags = if name == "uniq" {
                UNIQ_VALUED
            } else {
                XXD_VALUED
            };
            let out = output_operand(args, flags).filter(|out| *out != "-");
            outputs.extend(out.and_then(path));
        }
        "find" | "sort" | "less" | "curl" | "wget" => {
            let flags: &[&str] = match name {
                "find" => &["-fls", "-fprint", "-fprint0", "-fprintf"],
                "sort" => &["-o", "--output"],
                "less" => &["-o", "-O", "--log-file", "--LOG-FILE"],
                "curl" => &[
                    "-o",
                    "--output",
                    "-D",
                    "--dump-header",
                    "-c",
                    "--cookie-jar",
                ],
                _ => &["-O", "--output-document", "-o", "--output-file"],
            };
            outputs.extend(options(args, flags).filter(|s| *s != "-").filter_map(path));
        }
        _ => {
            let valued: &[&str] = match name {
                "rm" | "rmdir" | "unlink" | "tee" => &[],
                "mkdir" => &["-m", "--mode"],
                "touch" => &["-r", "--reference", "-d", "--date", "-t", "--time"],
                "truncate" => &["-r", "--reference", "-s", "--size"],
                "shred" => &["-n", "--iterations", "-s", "--size", "--random-source"],
                "chmod" | "chown" | "chgrp" => &["--reference", "--from"],
                _ => return,
            };
            let mode = matches!(name, "chmod" | "chown" | "chgrp")
                && options(args, &["--reference"]).next().is_none();
            outputs.extend(
                operand_words(args, valued)
                    .skip(usize::from(mode))
                    .filter_map(path)
                    .filter(|file| name != "mkdir" || !file.is_dir()),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn git_reserves_the_worktree_only_for_unbounded_mutations() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        std::fs::create_dir(root.join(".git")).unwrap();
        std::fs::create_dir(root.join("sub")).unwrap();
        let claims = |command: &str| {
            let words: Vec<_> = command.split_whitespace().map(str::to_owned).collect();
            let mut out = Vec::new();
            collect(&root, &words, &mut out);
            out
        };
        for (command, files) in [
            ("cp -t sub input", &["sub/input"][..]),
            ("mv input sub", &["input", "sub/input"]),
            ("touch -r reference output", &["output"]),
            ("sed -i -e s/a/b/ output", &["output"]),
            ("sed -i -f script output", &["output"]),
            ("rm -- -file", &["-file"]),
            ("dd if=input of=output", &["output"]),
        ] {
            assert_eq!(
                claims(command),
                files.iter().map(|file| root.join(file)).collect::<Vec<_>>(),
                "{command}"
            );
        }
        for script in [
            "git -C sub reset --hard HEAD",
            "git -c color.ui=false -C sub clean -fd",
            "git clean -fd",
            "git checkout main",
            "git stash push -m save",
            "git stash pop",
            "git restore :/",
            "git add -A",
            "git add .",
            "git commit -am note",
        ] {
            assert_eq!(claims(script), [root.as_path()], "{script}");
        }
        for script in [
            "git -C sub restore -s HEAD -- file",
            "git checkout main -- sub/file",
            "git reset HEAD -- sub/file",
            "git stash push -m save -- sub/file",
            "git add -- sub/file",
            "git clean -f -- sub/file",
        ] {
            assert_eq!(claims(script), [root.join("sub/file")], "{script}");
        }
        for script in [
            "git status",
            "git diff -- sub/file",
            "git clean -ndx",
            "git stash list",
            "git add --dry-run -A",
        ] {
            assert!(claims(script).is_empty(), "{script}");
        }
    }
}
