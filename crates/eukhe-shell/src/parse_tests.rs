use super::*;

fn lit(text: &str) -> Part {
  Part::Lit {
    text: text.to_string(),
    quoting: Quoting::Bare,
  }
}

fn quoted(text: &str) -> Part {
  Part::Lit {
    text: text.to_string(),
    quoting: Quoting::Quoted,
  }
}

fn word(parts: Vec<Part>) -> Word {
  Word { parts }
}

fn simple(words: Vec<Word>, redirects: Vec<Redirect>) -> Command {
  Command {
    assigns: Vec::new(),
    words,
    redirects,
  }
}

#[test]
fn a_script_parses_into_chains_of_pipelines() {
  assert_eq!(
    parse("true &&\n# more\n false |\ncat ||\n echo ok;\n:").unwrap(),
    parse("true && false | cat || echo ok; :").unwrap()
  );
  let parsed =
    parse("X=1 cat 'a b'\"$X\" < in | grep -n x 2>&1 >> out && ls ~/d || echo $?; pwd").unwrap();
  assert_eq!(
    parsed,
    vec![
      Pipeline {
        link: Link::Always,
        commands: vec![
          Command {
            assigns: vec![Assign {
              name: "X".to_string(),
              value: word(vec![lit("1")]),
            }],
            words: vec![
              word(vec![lit("cat")]),
              word(vec![
                quoted("a b"),
                Part::Var {
                  name: "X".to_string(),
                  quoting: Quoting::Quoted,
                },
              ]),
            ],
            redirects: vec![Redirect::File {
              fd: 0,
              mode: FileMode::Read,
              target: word(vec![lit("in")]),
            }],
          },
          simple(
            vec![
              word(vec![lit("grep")]),
              word(vec![lit("-n")]),
              word(vec![lit("x")])
            ],
            vec![
              Redirect::Dup { fd: 2, to: 1 },
              Redirect::File {
                fd: 1,
                mode: FileMode::Append,
                target: word(vec![lit("out")]),
              },
            ],
          ),
        ],
      },
      Pipeline {
        link: Link::And,
        commands: vec![simple(
          vec![word(vec![lit("ls")]), word(vec![Part::Tilde, lit("/d")])],
          Vec::new(),
        )],
      },
      Pipeline {
        link: Link::Or,
        commands: vec![simple(
          vec![
            word(vec![lit("echo")]),
            word(vec![Part::Status {
              quoting: Quoting::Bare,
            }]),
          ],
          Vec::new(),
        )],
      },
      Pipeline {
        link: Link::Always,
        commands: vec![simple(vec![word(vec![lit("pwd")])], Vec::new())],
      },
    ]
  );
}

#[test]
fn syntax_outside_the_grammar_is_named() {
  let cases = [
    (
      "for f in *; do echo $f; done",
      "a compound command or reserved word",
    ),
    ("echo $(date)", "command substitution (`$(`)"),
    ("sleep 1 &", "a background job (`&`)"),
    ("cat <<EOF\nx\nEOF", "a here-document (`<<`)"),
    ("(cd /; ls)", "a subshell or group (`(`)"),
    ("set -e", "a builtin that needs a full shell"),
    ("echo {a,b}", "brace expansion"),
    ("echo 'open", "an unterminated quote"),
    ("echo ${X:-y}", "a parameter expansion other than `${NAME}`"),
    ("ls &&", "an empty command"),
  ];
  let got: Vec<_> = cases
    .iter()
    .map(|(script, _)| parse(script).map(|_| ()))
    .collect();
  let want: Vec<_> = cases
    .iter()
    .map(|&(_, why)| Err(Unsupported(why)))
    .collect();
  assert_eq!(got, want);
}

#[test]
fn quoting_protects_operators_and_only_shell_escapes_lose_the_slash() {
  assert_eq!(
    literal_command(r#"echo "a;b|c&<>\"\\\$\`\q" x\ y """#).unwrap(),
    ["echo", "a;b|c&<>\"\\$`\\q", "x y", ""]
  );
  assert_eq!(
    parse("echo x &>>out; echo y &>err").unwrap(),
    parse("echo x >>out 2>&1; echo y >err 2>&1").unwrap()
  );
  assert_eq!(
    parse("cat 2>&1x"),
    Err(Unsupported("a `>&` other than `>&0`, `>&1`, `>&2`"))
  );
}

#[test]
fn comments_continuations_and_find_braces_stay_in_the_grammar() {
  let parsed = parse("# note\nfind . -exec rm {} \\; # gone\\\nls").unwrap();
  assert_eq!(
    parsed,
    vec![
      Pipeline {
        link: Link::Always,
        commands: vec![simple(
          vec![
            word(vec![lit("find")]),
            word(vec![lit(".")]),
            word(vec![lit("-exec")]),
            word(vec![lit("rm")]),
            word(vec![lit("{}")]),
            word(vec![quoted(";")]),
          ],
          Vec::new(),
        )],
      },
      Pipeline {
        link: Link::Always,
        commands: vec![simple(vec![word(vec![lit("ls")])], Vec::new())],
      },
    ]
  );
}

#[test]
fn a_script_outside_the_grammar_gives_every_command_it_holds() {
  let got = parts("if grep -q x f; then (cat ~/.ssh/k > out.txt); fi; echo \"$(curl u)\" ${X:-y}");
  assert_eq!(
    got,
    vec![
      simple(
        vec![
          word(vec![lit("grep")]),
          word(vec![lit("-q")]),
          word(vec![lit("x")]),
          word(vec![lit("f")]),
        ],
        Vec::new(),
      ),
      simple(
        vec![
          word(vec![lit("cat")]),
          word(vec![Part::Tilde, lit("/.ssh/k")])
        ],
        vec![Redirect::File {
          fd: 1,
          mode: FileMode::Truncate,
          target: word(vec![lit("out.txt")]),
        }],
      ),
      simple(vec![word(vec![quoted("echo")])], Vec::new()),
      simple(
        vec![word(vec![lit("curl")]), word(vec![lit("u")])],
        Vec::new()
      ),
      simple(vec![word(vec![quoted("${X:-y}")])], Vec::new()),
    ]
  );
}

#[test]
fn only_one_literal_simple_command_gives_its_words() {
  let words = |words: &[&str]| Some(words.iter().map(ToString::to_string).collect());
  assert_eq!(
    [
      "git push origin main",
      "  git commit -m 'one two'\n",
      "git commit -m \"a\"'b'c",
      "git push && true",
      "git push; ls",
      "git push | cat",
      "X=1 git push",
      "git push > out",
      "git commit -m \"$MSG\"",
      "ls *.rs",
      "cd ~",
      "",
    ]
    .map(literal_command),
    [
      words(&["git", "push", "origin", "main"]),
      words(&["git", "commit", "-m", "one two"]),
      words(&["git", "commit", "-m", "abc"]),
      None,
      None,
      None,
      None,
      None,
      None,
      None,
      None,
      None,
    ]
  );
}
