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
