//! `ls`, `mkdir`, `rm`, `rmdir`, `touch`, `cp`, `mv`.

use std::io::Write as _;
use std::path::Path;

use super::{reason, Options, Output};

/// `ls` with `-1`, `-a`, `-A`: one name per line, as when its output is
/// not a terminal.
pub(super) fn ls(options: Options<'_>, cwd: &Path) -> Output {
    let Options {
        set, mut operands, ..
    } = options;
    if operands.is_empty() {
        operands.push(".");
    }
    operands.sort_unstable();
    let mut out = Output::default();
    let (mut files, mut dirs) = (Vec::new(), Vec::new());
    for operand in operands {
        match std::fs::metadata(cwd.join(operand)) {
            Ok(meta) if meta.is_dir() => dirs.push(operand),
            Ok(_) => files.push(operand),
            Err(error) => out.fail(
                "ls",
                &format!("cannot access '{operand}': {}", reason(&error)),
                2,
            ),
        }
    }
    let headers = files.len() + dirs.len() > 1;
    for file in files {
        let _ = writeln!(out.stdout, "{file}");
    }
    let hidden = set.contains(['a', 'A']);
    for dir in dirs {
        match std::fs::read_dir(cwd.join(dir)) {
            Ok(entries) => {
                let mut names: Vec<String> = entries
                    .filter_map(Result::ok)
                    .map(|entry| entry.file_name().to_string_lossy().into_owned())
                    .filter(|name| hidden || !name.starts_with('.'))
                    .collect();
                names.sort();
                if headers {
                    if !out.stdout.is_empty() {
                        out.stdout.push(b'\n');
                    }
                    let _ = writeln!(out.stdout, "{dir}:");
                }
                if set.contains('a') {
                    out.stdout.extend_from_slice(b".\n..\n");
                }
                for name in names {
                    let _ = writeln!(out.stdout, "{name}");
                }
            }
            Err(error) => out.fail(
                "ls",
                &format!("cannot open directory '{dir}': {}", reason(&error)),
                2,
            ),
        }
    }
    out
}

/// Apply a change to every operand, reporting failures in operand order.
fn change(
    name: &str,
    action: &str,
    operands: Vec<&str>,
    cwd: &Path,
    apply: impl Fn(&Path) -> std::io::Result<()>,
) -> Output {
    let mut out = Output::default();
    for operand in operands {
        if let Err(error) = apply(&cwd.join(operand)) {
            out.fail(
                name,
                &format!("{action} '{operand}': {}", reason(&error)),
                1,
            );
        }
    }
    out
}

pub(super) fn mkdir(options: Options<'_>, cwd: &Path) -> Output {
    let parents = options.set.contains('p');
    change(
        "mkdir",
        "cannot create directory",
        options.operands,
        cwd,
        |path| {
            if parents {
                std::fs::create_dir_all(path)
            } else {
                std::fs::create_dir(path)
            }
        },
    )
}

pub(super) fn rm(options: Options<'_>, cwd: &Path) -> Output {
    let recursive = options.set.contains(['r', 'R']);
    let force = options.set.contains('f');
    let mut out = Output::default();
    for operand in options.operands {
        let path = cwd.join(operand);
        if recursive && std::fs::canonicalize(&path).is_ok_and(|real| real.parent().is_none()) {
            out.fail(
                "rm",
                &format!("it is dangerous to operate recursively on '{operand}'"),
                1,
            );
            continue;
        }
        let removed = std::fs::symlink_metadata(&path).and_then(|meta| {
            if !meta.is_dir() {
                std::fs::remove_file(&path)
            } else if recursive {
                std::fs::remove_dir_all(&path)
            } else {
                Err(std::io::ErrorKind::IsADirectory.into())
            }
        });
        if let Err(error) = removed {
            if force && error.kind() == std::io::ErrorKind::NotFound {
                continue;
            }
            out.fail(
                "rm",
                &format!("cannot remove '{operand}': {}", reason(&error)),
                1,
            );
        }
    }
    out
}

pub(super) fn rmdir(options: Options<'_>, cwd: &Path) -> Output {
    change("rmdir", "failed to remove", options.operands, cwd, |path| {
        std::fs::remove_dir(path)
    })
}

pub(super) fn touch(options: Options<'_>, cwd: &Path) -> Output {
    change("touch", "cannot touch", options.operands, cwd, |path| {
        std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .and_then(|file| file.set_modified(std::time::SystemTime::now()))
    })
}

/// Copy `from` to `to`, directories whole.
fn copy_tree(from: &Path, to: &Path) -> std::io::Result<()> {
    if std::fs::metadata(from)?.is_dir() {
        std::fs::create_dir_all(to)?;
        for entry in std::fs::read_dir(from)? {
            let entry = entry?;
            copy_tree(&entry.path(), &to.join(entry.file_name()))?;
        }
        Ok(())
    } else {
        std::fs::copy(from, to).map(|_| ())
    }
}

/// The sources and where each goes: into the last operand when it is a
/// directory, else onto it (one source only).
fn transfer(
    name: &str,
    mut operands: Vec<&str>,
    cwd: &Path,
    apply: impl Fn(&Path, &Path, &str) -> Result<(), String>,
) -> Output {
    let mut out = Output::default();
    let Some(target) = operands.pop() else {
        out.fail(name, "missing file operand", 1);
        return out;
    };
    if operands.is_empty() {
        out.fail(
            name,
            &format!("missing destination file operand after '{target}'"),
            1,
        );
        return out;
    }
    let target_path = cwd.join(target);
    let directory = target_path.is_dir();
    if !directory && operands.len() > 1 {
        out.fail(name, &format!("target '{target}': Not a directory"), 1);
        return out;
    }
    for source in operands {
        let child = Path::new(source).file_name().filter(|_| directory);
        let destination = child.map(|file| target_path.join(file));
        if let Err(text) = apply(
            &cwd.join(source),
            destination.as_deref().unwrap_or(&target_path),
            source,
        ) {
            out.fail(name, &text, 1);
        }
    }
    out
}

pub(super) fn cp(options: Options<'_>, cwd: &Path) -> Output {
    let recursive = options.set.contains(['r', 'R']);
    transfer("cp", options.operands, cwd, |from, target, source| {
        if !recursive && from.is_dir() {
            return Err(format!("-r not specified; omitting directory '{source}'"));
        }
        copy_tree(from, target)
            .map_err(|error| format!("cannot copy '{source}': {}", reason(&error)))
    })
}

pub(super) fn mv(options: Options<'_>, cwd: &Path) -> Output {
    transfer("mv", options.operands, cwd, |from, target, source| {
        std::fs::rename(from, target)
            .map_err(|error| format!("cannot move '{source}': {}", reason(&error)))
    })
}

#[cfg(test)]
mod tests {
    use super::super::captured;
    use super::*;

    fn argv(words: &[&str]) -> Vec<String> {
        words.iter().map(ToString::to_string).collect()
    }

    fn stdout(text: &str) -> Output {
        Output {
            stdout: text.as_bytes().to_vec(),
            ..Output::default()
        }
    }

    #[test]
    fn file_commands_change_the_tree_and_list_it() {
        let dir = tempfile::tempdir().unwrap();
        let cwd = dir.path();
        let steps: Vec<Option<Output>> = [
            &["mkdir", "-p", "a/b"][..],
            &["touch", "a/b/f", "g"],
            &["cp", "-r", "a", "c"],
            &["mv", "g", "a"],
            &["ls", "a", "c/b", "g"],
            &["rm", "a/b"],
            &["rm", "-rf", "a/b", "missing"],
            &["rmdir", "c"],
            &["ls", "-la"],
        ]
        .iter()
        .map(|words| captured(&argv(words), cwd, b""))
        .collect();
        assert_eq!(
            steps,
            vec![
                Some(Output::default()),
                Some(Output::default()),
                Some(Output::default()),
                Some(Output::default()),
                Some(Output {
                    stdout: b"a:\nb\ng\n\nc/b:\nf\n".to_vec(),
                    stderr: b"ls: cannot access 'g': No such file or directory\n".to_vec(),
                    status: 2,
                }),
                Some(Output {
                    stderr: b"rm: cannot remove 'a/b': Is a directory\n".to_vec(),
                    status: 1,
                    ..Output::default()
                }),
                Some(Output::default()),
                Some(Output {
                    stderr: b"rmdir: failed to remove 'c': Directory not empty\n".to_vec(),
                    status: 1,
                    ..Output::default()
                }),
                None,
            ]
        );
        assert_eq!(
            captured(&argv(&["ls", "-a"]), cwd, b""),
            Some(stdout(".\n..\na\nc\n"))
        );
    }
}
