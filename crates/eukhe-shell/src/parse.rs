//! The grammar the interpreter runs: lists of `&&`/`||` chains of
//! pipelines of simple commands (assignments, words, redirections). Any
//! other syntax is [`Unsupported`]: the script then runs whole in the
//! external shell.

/// Syntax outside the grammar, named for the reader.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Unsupported(pub &'static str);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Link {
    /// First pipeline, or after a newline or `;`.
    Always,
    /// `&&`: runs when the previous pipeline succeeded.
    And,
    /// `||`: runs when the previous pipeline failed.
    Or,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Pipeline {
    pub link: Link,
    pub commands: Vec<Command>,
}

/// One simple command: a step.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Command {
    pub assigns: Vec<Assign>,
    pub words: Vec<Word>,
    pub redirects: Vec<Redirect>,
}

/// `NAME=value`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Assign {
    pub name: String,
    pub value: Word,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Word {
    pub parts: Vec<Part>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Quoting {
    /// Subject to field splitting and pathname expansion.
    Bare,
    /// Inside quotes, or escaped.
    Quoted,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Part {
    Lit {
        text: String,
        quoting: Quoting,
    },
    /// `$NAME`, `${NAME}`.
    Var {
        name: String,
        quoting: Quoting,
    },
    /// `$?`.
    Status {
        quoting: Quoting,
    },
    /// A leading `~`.
    Tilde,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Redirect {
    pub fd: u32,
    pub op: RedirectOp,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum RedirectOp {
    /// `<`.
    Read(Word),
    /// `>`.
    Write(Word),
    /// `>>`.
    Append(Word),
    /// `>&N`: the fd goes where fd N goes.
    Dup(u32),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WriteMode {
    Truncate,
    Append,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Token {
    Word(Word),
    Newline,
    Join(Link),
    Pipe,
    /// `<`, `>`, `>>` before their target word.
    Redirect {
        fd: u32,
        op: RedirectKind,
    },
    /// `>&N`.
    Dup {
        fd: u32,
        to: u32,
    },
    /// `&>`, `&>>` before their target word.
    Both(WriteMode),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RedirectKind {
    Read,
    Write(WriteMode),
}

impl RedirectKind {
    /// The redirection of `word` this kind names.
    fn op(self, word: Word) -> RedirectOp {
        match self {
            Self::Read => RedirectOp::Read(word),
            Self::Write(WriteMode::Truncate) => RedirectOp::Write(word),
            Self::Write(WriteMode::Append) => RedirectOp::Append(word),
        }
    }
}

/// Words that start syntax outside the grammar at command position.
const RESERVED: &[&str] = &[
    "if", "then", "else", "elif", "fi", "for", "while", "until", "do", "done", "case", "esac",
    "function", "select", "time", "coproc", "{", "}", "!", "[[", "]]",
];

/// Builtins whose meaning needs a real shell's state.
const SHELL_ONLY: &[&str] = &[
    "set",
    "source",
    ".",
    "eval",
    "exec",
    "trap",
    "read",
    "shift",
    "alias",
    "unalias",
    "local",
    "return",
    "declare",
    "typeset",
    "readonly",
    "let",
    "wait",
    "jobs",
    "fg",
    "bg",
    "disown",
    "getopts",
    "hash",
    "ulimit",
    "umask",
    "pushd",
    "popd",
    "dirs",
    "builtin",
    "command",
    "type",
    "enable",
    "shopt",
    "caller",
    "compgen",
    "complete",
    "history",
    "logout",
    "times",
    "suspend",
    "mapfile",
    "readarray",
    "break",
    "continue",
];

/// The script's pipelines, or the first syntax outside the grammar.
pub(crate) fn parse(source: &str) -> Result<Vec<Pipeline>, Unsupported> {
    let mut tokens = lex(source)?.into_iter().peekable();
    let mut list = Vec::new();
    let mut commands = Vec::new();
    let mut link = Link::Always;
    loop {
        while tokens.next_if_eq(&Token::Newline).is_some() {}
        if tokens.peek().is_none() && commands.is_empty() && link == Link::Always {
            return Ok(list);
        }
        let (command, next) = command(&mut tokens)?;
        commands.push(command);
        if let Some(next) = next {
            list.push(Pipeline { link, commands });
            commands = Vec::new();
            link = next;
        }
    }
}

/// The simple commands of a script outside the grammar, found without
/// running it, to name what the script as a whole may do: the script is
/// cut at every `(`, `)`, `` ` ``, `$(`, `;`, `&`, `|` and newline (not
/// inside single quotes), the reserved words that open each piece are
/// dropped, and each piece parses as a command of the grammar. A piece
/// that still does not parse gives one command of its blank-separated
/// words, quotes removed (a leading `~` stays the home directory), with
/// the words after `<`, `>` and `>>` as redirection targets. The result
/// over-approximates: a piece may be no command at all.
pub(crate) fn parts(source: &str) -> Vec<Command> {
    let mut pieces = Vec::new();
    let mut quoted = false;
    let mut start = 0;
    for (at, c) in source.char_indices() {
        if c == '\'' {
            quoted = !quoted;
        } else if !quoted && matches!(c, '(' | ')' | '`' | ';' | '&' | '|' | '\n') {
            let piece = &source[start..at];
            pieces.push(if c == '(' {
                piece.strip_suffix('$').unwrap_or(piece)
            } else {
                piece
            });
            start = at + 1;
        }
    }
    pieces.push(&source[start..]);
    let mut commands = Vec::new();
    for piece in pieces {
        let words: Vec<_> = piece
            .split_whitespace()
            .skip_while(|word| RESERVED.contains(word))
            .collect();
        if let Ok(list) = parse(&words.join(" ")) {
            commands.extend(list.into_iter().flat_map(|pipeline| pipeline.commands));
            continue;
        }
        let mut command = Command::default();
        let mut redirect: Option<RedirectKind> = None;
        for raw in words {
            let rest = raw.trim_start_matches(|c: char| c.is_ascii_digit());
            let (kind, text) = if let Some(text) = rest.strip_prefix(">>") {
                (Some(RedirectKind::Write(WriteMode::Append)), text)
            } else if let Some(text) = rest.strip_prefix('>') {
                (Some(RedirectKind::Write(WriteMode::Truncate)), text)
            } else if rest.starts_with('<') {
                (Some(RedirectKind::Read), rest.trim_start_matches('<'))
            } else {
                (None, raw)
            };
            let text: String = text.chars().filter(|&c| c != '\'' && c != '"').collect();
            let pending = redirect.take();
            let kind = kind.or(pending);
            if text.is_empty() {
                redirect = kind;
                continue;
            }
            let word = match text.strip_prefix('~') {
                Some(rest) if rest.is_empty() || rest.starts_with('/') => Word {
                    parts: vec![
                        Part::Tilde,
                        Part::Lit {
                            text: rest.to_string(),
                            quoting: Quoting::Quoted,
                        },
                    ],
                },
                Some(_) | None => Word {
                    parts: vec![Part::Lit {
                        text,
                        quoting: Quoting::Quoted,
                    }],
                },
            };
            match kind {
                None => command.words.push(word),
                Some(kind) => command.redirects.push(Redirect {
                    fd: u32::from(kind != RedirectKind::Read),
                    op: kind.op(word),
                }),
            }
        }
        if !(command.words.is_empty() && command.redirects.is_empty()) {
            commands.push(command);
        }
    }
    commands
}

type Tokens = std::iter::Peekable<std::vec::IntoIter<Token>>;

/// A redirection's target word.
fn target(tokens: &mut Tokens) -> Result<Word, Unsupported> {
    let Some(Token::Word(word)) = tokens.next() else {
        return Err(Unsupported("a redirection without a target"));
    };
    Ok(word)
}

/// A pipe continues this pipeline; every other separator starts a new one.
fn command(tokens: &mut Tokens) -> Result<(Command, Option<Link>), Unsupported> {
    let mut command = Command::default();
    let next = loop {
        match tokens.next() {
            Some(Token::Word(word)) => {
                if command.words.is_empty() {
                    if let Some(assign) = assignment(&word)? {
                        command.assigns.push(assign);
                        continue;
                    }
                    if let Some(name) = bare_literal(&word) {
                        if RESERVED.contains(&name) {
                            return Err(Unsupported("a compound command or reserved word"));
                        }
                        if SHELL_ONLY.contains(&name) {
                            return Err(Unsupported("a builtin that needs a full shell"));
                        }
                    }
                }
                command.words.push(word);
            }
            Some(Token::Redirect { fd, op }) => {
                command.redirects.push(Redirect {
                    fd,
                    op: op.op(target(tokens)?),
                });
            }
            Some(Token::Dup { fd, to }) => {
                command.redirects.push(Redirect {
                    fd,
                    op: RedirectOp::Dup(to),
                });
            }
            Some(Token::Both(mode)) => {
                let op = RedirectKind::Write(mode).op(target(tokens)?);
                command.redirects.push(Redirect { fd: 1, op });
                command.redirects.push(Redirect {
                    fd: 2,
                    op: RedirectOp::Dup(1),
                });
            }
            Some(Token::Pipe) => break None,
            Some(Token::Newline) | None => break Some(Link::Always),
            Some(Token::Join(link)) => break Some(link),
        }
    };
    if command.assigns.is_empty() && command.words.is_empty() && command.redirects.is_empty() {
        return Err(Unsupported("an empty command"));
    }
    Ok((command, next))
}

/// The word's text when it is one unquoted literal.
fn bare_literal(word: &Word) -> Option<&str> {
    let [Part::Lit {
        text,
        quoting: Quoting::Bare,
    }] = word.parts.as_slice()
    else {
        return None;
    };
    Some(text)
}

/// The words of `script` when it is exactly one simple command whose every
/// word is literal text (quotes removed; no variable, `$?`, `~` or
/// pathname pattern), with no assignment or redirection: what runs is
/// these words, whatever the shell's state. Any other script: `None`.
#[must_use]
pub fn literal_command(script: &str) -> Option<Vec<String>> {
    let pipelines = parse(script).ok()?;
    let [pipeline] = pipelines.as_slice() else {
        return None;
    };
    let [command] = pipeline.commands.as_slice() else {
        return None;
    };
    if !command.assigns.is_empty() || !command.redirects.is_empty() {
        return None;
    }
    command.words.iter().map(literal_text).collect()
}

/// The text of a word made only of literals, none of them a bare pattern.
fn literal_text(word: &Word) -> Option<String> {
    word.parts
        .iter()
        .map(|part| match part {
            Part::Lit { text, quoting } => (*quoting == Quoting::Quoted
                || !text.contains(['*', '?', '[']))
            .then_some(text.as_str()),
            Part::Var { .. } | Part::Status { .. } | Part::Tilde => None,
        })
        .collect()
}

fn is_name(name: &str) -> bool {
    let mut chars = name.chars();
    chars
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// `NAME=value` when the word starts with an unquoted `NAME=`.
fn assignment(word: &Word) -> Result<Option<Assign>, Unsupported> {
    let Some(Part::Lit {
        text,
        quoting: Quoting::Bare,
    }) = word.parts.first()
    else {
        return Ok(None);
    };
    let Some((name, value)) = text.split_once('=') else {
        return Ok(None);
    };
    if name.ends_with('+') && is_name(&name[..name.len() - 1]) {
        return Err(Unsupported("an appending assignment (`+=`)"));
    }
    if !is_name(name) {
        return Ok(None);
    }
    let mut parts = Vec::with_capacity(word.parts.len());
    if !value.is_empty() {
        parts.push(Part::Lit {
            text: value.to_string(),
            quoting: Quoting::Bare,
        });
    }
    parts.extend(word.parts[1..].iter().cloned());
    Ok(Some(Assign {
        name: name.to_string(),
        value: Word { parts },
    }))
}

/// Append text to the word being built, merging with its last literal.
fn push_text(word: &mut Option<Word>, text: &str, quoting: Quoting) {
    let word = word.get_or_insert_with(Word::default);
    if let Some(Part::Lit {
        text: last,
        quoting: last_quoting,
    }) = word.parts.last_mut()
    {
        if *last_quoting == quoting {
            last.push_str(text);
            return;
        }
    }
    word.parts.push(Part::Lit {
        text: text.to_string(),
        quoting,
    });
}

fn flush(word: &mut Option<Word>, tokens: &mut Vec<Token>) {
    if let Some(word) = word.take() {
        tokens.push(Token::Word(word));
    }
}

/// A `$` at `chars[*at]`: a parameter, or a literal `$`.
fn dollar(
    chars: &[char],
    at: &mut usize,
    word: &mut Option<Word>,
    quoting: Quoting,
) -> Result<(), Unsupported> {
    let next = chars.get(*at + 1).copied();
    match next {
        Some('(') => Err(Unsupported("command substitution (`$(`)")),
        Some('\'') => Err(Unsupported("ANSI-C quoting (`$'`)")),
        Some('"') => Err(Unsupported("locale quoting (`$\"`)")),
        Some('?') => {
            *at += 2;
            word.get_or_insert_with(Word::default)
                .parts
                .push(Part::Status { quoting });
            Ok(())
        }
        Some('{') => {
            let start = *at + 2;
            let Some(len) = chars[start..].iter().position(|&c| c == '}') else {
                return Err(Unsupported("an unterminated `${`"));
            };
            let name: String = chars[start..start + len].iter().collect();
            if !is_name(&name) {
                return Err(Unsupported("a parameter expansion other than `${NAME}`"));
            }
            *at = start + len + 1;
            word.get_or_insert_with(Word::default)
                .parts
                .push(Part::Var { name, quoting });
            Ok(())
        }
        Some(c) if c.is_ascii_alphabetic() || c == '_' => {
            let start = *at + 1;
            let len = chars[start..]
                .iter()
                .position(|&c| !(c.is_ascii_alphanumeric() || c == '_'))
                .unwrap_or(chars.len() - start);
            let name: String = chars[start..start + len].iter().collect();
            *at = start + len;
            word.get_or_insert_with(Word::default)
                .parts
                .push(Part::Var { name, quoting });
            Ok(())
        }
        Some(c) if c.is_ascii_digit() || matches!(c, '@' | '*' | '#' | '$' | '!' | '-') => {
            Err(Unsupported("a special or positional parameter"))
        }
        _ => {
            *at += 1;
            push_text(word, "$", quoting);
            Ok(())
        }
    }
}

/// The digits of the word being built when it is a bare number: the fd
/// of the redirection that follows it.
fn take_fd(word: &mut Option<Word>) -> Option<u32> {
    let fd = word
        .as_ref()
        .and_then(bare_literal)
        .filter(|text| text.chars().all(|c| c.is_ascii_digit()))
        .and_then(|text| text.parse().ok())?;
    *word = None;
    Some(fd)
}

/// Characters that end an unquoted word.
fn ends_word(c: char) -> bool {
    matches!(
        c,
        ' ' | '\t' | '\n' | ';' | '&' | '|' | '<' | '>' | '(' | ')'
    )
}

#[allow(clippy::too_many_lines)] // One scanner over the whole token grammar reads best in one place.
fn lex(source: &str) -> Result<Vec<Token>, Unsupported> {
    let chars: Vec<char> = source.chars().collect();
    let mut tokens = Vec::new();
    let mut word: Option<Word> = None;
    let mut at = 0;
    let mut quoting = Quoting::Bare;
    while let Some(&c) = chars.get(at) {
        let next = chars.get(at + 1).copied();
        match c {
            '"' => {
                // An empty `""` is still a word.
                quoting = if quoting == Quoting::Bare {
                    push_text(&mut word, "", Quoting::Quoted);
                    Quoting::Quoted
                } else {
                    Quoting::Bare
                };
                at += 1;
            }
            '`' => return Err(Unsupported("command substitution (`` ` ``)")),
            '$' => dollar(&chars, &mut at, &mut word, quoting)?,
            '\\' => match next {
                Some('\n') => at += 2,
                Some(escaped)
                    if quoting == Quoting::Bare || matches!(escaped, '$' | '`' | '"' | '\\') =>
                {
                    push_text(&mut word, escaped.encode_utf8(&mut [0; 4]), Quoting::Quoted);
                    at += 2;
                }
                _ => {
                    push_text(&mut word, "\\", quoting);
                    at += 1;
                }
            },
            c if quoting == Quoting::Quoted => {
                push_text(&mut word, c.encode_utf8(&mut [0; 4]), quoting);
                at += 1;
            }
            ' ' | '\t' => {
                flush(&mut word, &mut tokens);
                at += 1;
            }
            '\n' => {
                flush(&mut word, &mut tokens);
                tokens.push(Token::Newline);
                at += 1;
            }
            '#' if word.is_none() => {
                while chars.get(at).is_some_and(|&c| c != '\n') {
                    at += 1;
                }
            }
            ';' | '&' | '|' => {
                let (token, width) = match (c, next) {
                    (';', Some(';')) => return Err(Unsupported("a `;;` outside `case`")),
                    (';', _) => (Token::Join(Link::Always), 1),
                    ('&', Some('&')) => (Token::Join(Link::And), 2),
                    ('&', Some('>')) if chars.get(at + 2) == Some(&'>') => {
                        (Token::Both(WriteMode::Append), 3)
                    }
                    ('&', Some('>')) => (Token::Both(WriteMode::Truncate), 2),
                    ('&', _) => return Err(Unsupported("a background job (`&`)")),
                    ('|', Some('|')) => (Token::Join(Link::Or), 2),
                    ('|', Some('&')) => return Err(Unsupported("a `|&` pipe")),
                    _ => (Token::Pipe, 1),
                };
                flush(&mut word, &mut tokens);
                tokens.push(token);
                at += width;
            }
            '<' | '>' => {
                let fd = take_fd(&mut word);
                flush(&mut word, &mut tokens);
                let fd = fd.unwrap_or_else(|| u32::from(c == '>'));
                if fd > 2 {
                    return Err(Unsupported("a file descriptor above 2"));
                }
                let (op, width) = match (c, next) {
                    ('<', Some('<')) => return Err(Unsupported("a here-document (`<<`)")),
                    ('<', Some('(')) => return Err(Unsupported("process substitution (`<(`)")),
                    ('<', Some('>' | '&')) => {
                        return Err(Unsupported("a `<>` or `<&` redirection"))
                    }
                    ('<', _) => (RedirectKind::Read, 1),
                    ('>', Some('>')) => (RedirectKind::Write(WriteMode::Append), 2),
                    ('>', Some('&')) => {
                        let Some(&to @ ('0' | '1' | '2')) = chars
                            .get(at + 2)
                            .filter(|_| chars.get(at + 3).is_none_or(|&c| ends_word(c)))
                        else {
                            return Err(Unsupported("a `>&` other than `>&0`, `>&1`, `>&2`"));
                        };
                        tokens.push(Token::Dup {
                            fd,
                            to: u32::from(to) - u32::from('0'),
                        });
                        at += 3;
                        continue;
                    }
                    ('>', Some('(')) => return Err(Unsupported("process substitution (`>(`)")),
                    _ => (
                        RedirectKind::Write(WriteMode::Truncate),
                        1 + usize::from(next == Some('|')),
                    ),
                };
                tokens.push(Token::Redirect { fd, op });
                at += width;
            }
            '(' | ')' => return Err(Unsupported("a subshell or group (`(`)")),
            '\'' => {
                let start = at + 1;
                let Some(len) = chars[start..].iter().position(|&c| c == '\'') else {
                    return Err(Unsupported("an unterminated quote"));
                };
                let text: String = chars[start..start + len].iter().collect();
                push_text(&mut word, &text, Quoting::Quoted);
                at = start + len + 1;
            }
            '~' if word.is_none() && next.is_none_or(|c| c == '/' || ends_word(c)) => {
                word.get_or_insert_with(Word::default)
                    .parts
                    .push(Part::Tilde);
                at += 1;
            }
            '{' => {
                let rest: String = chars[at + 1..]
                    .iter()
                    .take_while(|&&c| !ends_word(c) && c != '\'' && c != '"')
                    .collect();
                if rest
                    .split_once('}')
                    .is_some_and(|(inner, _)| inner.contains(',') || inner.contains(".."))
                {
                    return Err(Unsupported("brace expansion"));
                }
                push_text(&mut word, "{", Quoting::Bare);
                at += 1;
            }
            c => {
                push_text(&mut word, c.encode_utf8(&mut [0; 4]), Quoting::Bare);
                at += 1;
            }
        }
    }
    if quoting == Quoting::Quoted {
        return Err(Unsupported("an unterminated quote"));
    }
    flush(&mut word, &mut tokens);
    Ok(tokens)
}

#[cfg(test)]
mod tests {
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
            parse("X=1 cat 'a b'\"$X\" < in | grep -n x 2>&1 >> out && ls ~/d || echo $?; pwd")
                .unwrap();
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
                            redirects: vec![Redirect {
                                fd: 0,
                                op: RedirectOp::Read(word(vec![lit("in")])),
                            }],
                        },
                        simple(
                            vec![
                                word(vec![lit("grep")]),
                                word(vec![lit("-n")]),
                                word(vec![lit("x")])
                            ],
                            vec![
                                Redirect {
                                    fd: 2,
                                    op: RedirectOp::Dup(1),
                                },
                                Redirect {
                                    fd: 1,
                                    op: RedirectOp::Append(word(vec![lit("out")])),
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
        let got =
            parts("if grep -q x f; then (cat ~/.ssh/k > out.txt); fi; echo \"$(curl u)\" ${X:-y}");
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
                    vec![Redirect {
                        fd: 1,
                        op: RedirectOp::Write(word(vec![lit("out.txt")])),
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
}
