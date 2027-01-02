#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Lang {
  Rust,
  Script,
  Python,
  Bend,
  Shell,
}

type Swap = (&'static str, &'static str);

const COMMON_SWAPS: &[Swap] = &[
  ("<", "<="),
  ("<=", "<"),
  (">", ">="),
  (">=", ">"),
  ("+", "-"),
  ("-", "+"),
  ("*", "+"),
];
const EQUALITY_SWAPS: &[Swap] = &[("==", "!="), ("!=", "==")];
const LOGIC_SWAPS: &[Swap] = &[("&&", "||"), ("||", "&&")];
const BOOLEAN_SWAPS: &[Swap] = &[("true", "false"), ("false", "true")];
const STRICT_SWAPS: &[Swap] = &[("===", "!=="), ("!==", "===")];
const PYTHON_SWAPS: &[Swap] = &[
  ("and", "or"),
  ("or", "and"),
  ("True", "False"),
  ("False", "True"),
];
const CONSTRUCTOR_SWAPS: &[Swap] = &[("True{}", "False{}"), ("False{}", "True{}")];

/// Each language's file extensions, comment marker and token swap groups.
struct LangFacts {
  lang: Lang,
  extensions: &'static [&'static str],
  comment: &'static str,
  swaps: &'static [&'static [Swap]],
}

const LANG_FACTS: &[LangFacts] = &[
  LangFacts {
    lang: Lang::Rust,
    extensions: &["rs"],
    comment: "//",
    swaps: &[EQUALITY_SWAPS, LOGIC_SWAPS, BOOLEAN_SWAPS],
  },
  LangFacts {
    lang: Lang::Script,
    extensions: &["ts", "tsx", "js", "jsx", "mjs", "cjs", "mts", "cts"],
    comment: "//",
    swaps: &[EQUALITY_SWAPS, LOGIC_SWAPS, BOOLEAN_SWAPS, STRICT_SWAPS],
  },
  LangFacts {
    lang: Lang::Python,
    extensions: &["py"],
    comment: "#",
    swaps: &[EQUALITY_SWAPS, PYTHON_SWAPS],
  },
  LangFacts {
    lang: Lang::Bend,
    extensions: &["bend"],
    comment: "#",
    swaps: &[CONSTRUCTOR_SWAPS, LOGIC_SWAPS],
  },
  LangFacts {
    lang: Lang::Shell,
    extensions: &["sh", "bash", "zsh", "ksh"],
    comment: "#",
    swaps: &[EQUALITY_SWAPS, LOGIC_SWAPS],
  },
];

fn lang_facts(lang: Lang) -> &'static LangFacts {
  LANG_FACTS
    .iter()
    .find(|facts| facts.lang == lang)
    .expect("every language has its facts")
}

impl Lang {
  pub(crate) fn of(path: &str, text: &str) -> Option<Self> {
    if let Some(extension) = std::path::Path::new(path).extension() {
      return LANG_FACTS
        .iter()
        .find(|facts| facts.extensions.iter().any(|ext| extension == *ext))
        .map(|facts| facts.lang);
    }
    let mut words = text
      .strip_prefix("#!")?
      .lines()
      .next()?
      .split_ascii_whitespace();
    let program = words.next()?.rsplit('/').next()?;
    let interpreter = if program == "env" {
      words.find(|word| !word.starts_with('-') && !word.contains('='))?
    } else {
      program
    };
    match interpreter {
      "sh" | "bash" | "dash" | "zsh" | "ksh" => Some(Self::Shell),
      "python" | "python3" => Some(Self::Python),
      "node" | "bun" | "deno" => Some(Self::Script),
      _ => None,
    }
  }

  fn comment(self) -> &'static str {
    lang_facts(self).comment
  }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Mutant {
  pub(crate) path: String,
  pub(crate) line: u32,
  pub(crate) text: String,
  pub(crate) change: String,
}

fn code_mask(lang: Lang, line: &str) -> Vec<bool> {
  let bytes = line.as_bytes();
  let comment = lang.comment().as_bytes();
  let mut mask = vec![true; bytes.len()];
  let mut i = 0;
  while i < bytes.len() {
    if bytes[i..].starts_with(comment) {
      mask[i..].fill(false);
      break;
    }
    let quote = bytes[i];
    let opens = quote == b'"'
      || (quote == b'\'' && {
        // A char literal ('x', '\n'); a lifetime ('a) is code.
        if lang == Lang::Rust {
          bytes.get(i + 1) == Some(&b'\\') || bytes.get(i + 2) == Some(&b'\'')
        } else {
          lang != Lang::Bend
        }
      })
      || (quote == b'`' && lang == Lang::Script);
    if !opens {
      i += 1;
      continue;
    }
    let start = i;
    i += 1;
    while i < bytes.len() && bytes[i] != quote {
      i += if bytes[i] == b'\\' { 2 } else { 1 };
    }
    let end = (i + 1).min(bytes.len());
    mask[start..end].fill(false);
    i = end;
  }
  mask
}

fn word(byte: u8) -> bool {
  byte.is_ascii_alphanumeric() || byte == b'_'
}

fn places<'a>(line: &'a str, mask: &'a [bool], token: &'a str) -> impl Iterator<Item = usize> + 'a {
  let bytes = line.as_bytes();
  let spaced = !word(token.as_bytes()[0]);
  line
    .match_indices(token)
    .map(|(at, _)| at)
    .filter(move |&at| mask[at..at + token.len()].iter().all(|code| *code))
    .filter(move |&at| {
      let before = at.checked_sub(1).map(|i| bytes[i]);
      let after = bytes.get(at + token.len()).copied();
      if spaced {
        before == Some(b' ') && after == Some(b' ')
      } else {
        !before.is_some_and(|b| word(b) || b == b'.')
          && !after.is_some_and(|b| word(b) || (token.ends_with('}') && b == b'{'))
      }
    })
}

/// The token swaps of a language: (from, to).
fn swaps(lang: Lang) -> impl Iterator<Item = Swap> {
  COMMON_SWAPS
    .iter()
    .chain(lang_facts(lang).swaps.iter().copied().flatten())
    .copied()
}

const BEND_CALLS: &[(&str, &[&str])] = &[
  (".is_lt(", &["is_le", "is_gt"]),
  (".is_le(", &["is_lt"]),
  (".is_gt(", &["is_ge", "is_lt"]),
  (".is_ge(", &["is_gt"]),
  (".is_eq(", &["is_ne"]),
  (".is_ne(", &["is_eq"]),
  (".add(", &["sub"]),
  (".sub(", &["add"]),
  (".mul(", &["add"]),
  (".and(", &["or"]),
  (".or(", &["and"]),
  (".min(", &["max"]),
  (".max(", &["min"]),
];

pub(super) fn splice(text: &str, at: usize, len: usize, new: &str) -> String {
  [&text[..at], new, &text[at + len..]].concat()
}

fn numbers(lang: Lang, line: &str, mask: &[bool]) -> Vec<(usize, usize)> {
  let bytes = line.as_bytes();
  let mut found = Vec::new();
  let mut i = 0;
  while i < bytes.len() {
    if !bytes[i].is_ascii_digit() || !mask[i] {
      i += 1;
      continue;
    }
    let start = i;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
      i += 1;
    }
    let before = start.checked_sub(1).map(|j| bytes[j]);
    let after = bytes.get(i).copied();
    let alone = !before.is_some_and(|b| word(b) || b == b'.' || b == b'&')
      && match after {
        Some(b'n') => lang == Lang::Bend && !bytes.get(i + 1).copied().is_some_and(word),
        Some(b) => !word(b) && b != b'.',
        None => true,
      };
    if alone && i - start <= 9 {
      found.push((start, i - start));
    }
  }
  found
}

fn dropped_line(lang: Lang, line: &str, trimmed: &str) -> Option<String> {
  const DECLARES: &[&str] = &[
    "let ",
    "const ",
    "use ",
    "import ",
    "export ",
    "pub ",
    "fn ",
    "mod ",
    "type ",
    "struct ",
    "enum ",
    "impl ",
    "return",
    "#[",
    "@",
    "def ",
    "class ",
    "from ",
    "var ",
    "function ",
    "interface ",
  ];
  if DECLARES.iter().any(|word| trimmed.starts_with(word)) {
    return None;
  }
  if matches!(lang, Lang::Rust | Lang::Script) {
    return trimmed.ends_with(';').then(String::new);
  }
  if lang == Lang::Python {
    const BLOCKS: &[&str] = &[
      "if ", "elif ", "else", "for ", "while ", "try", "except", "finally", "with ", "pass",
      "break", "continue", "raise",
    ];
    if trimmed.ends_with([':', '(', '[', '{', ',', '\\'])
      || BLOCKS.iter().any(|word| trimmed.starts_with(word))
    {
      return None;
    }
    // An empty block is no Python: the statement becomes `pass`.
    let indent = &line[..line.len() - trimmed.len()];
    return Some(format!("{indent}pass"));
  }
  if lang == Lang::Shell {
    return Some(String::new());
  }
  None
}

pub(crate) fn of_line(lang: Lang, path: &str, number: u32, line: &str) -> Vec<Mutant> {
  let trimmed = line.trim_start();
  if trimmed.is_empty()
    || (number == 1 && trimmed.starts_with("#!"))
    || trimmed.starts_with(lang.comment())
    || trimmed.starts_with("/*")
    || trimmed.starts_with('*')
  {
    return Vec::new();
  }
  let mask = code_mask(lang, line);
  let mutant = |text, change| Mutant {
    path: path.to_owned(),
    line: number,
    text,
    change,
  };
  let replace = |at, old: &str, new: &str| {
    mutant(
      splice(line, at, old.len(), new),
      format!("`{old}` to `{new}`"),
    )
  };
  let mut found: Vec<_> = swaps(lang)
    .flat_map(|(from, to)| places(line, &mask, from).map(move |at| replace(at, from, to)))
    .collect();
  if lang == Lang::Bend {
    for &(call, others) in BEND_CALLS {
      let verb = call.trim_matches(['.', '(']);
      found.extend(
        line
          .match_indices(call)
          .filter(|(at, _)| mask[*at])
          .flat_map(move |(at, _)| others.iter().map(move |other| replace(at + 1, verb, other))),
      );
    }
  }
  found.extend(
    numbers(lang, line, &mask)
      .into_iter()
      .filter_map(|(at, len)| {
        let old = &line[at..at + len];
        old
          .parse::<u64>()
          .ok()
          .map(|value| replace(at, old, &value.saturating_add(1).to_string()))
      }),
  );
  if matches!(lang, Lang::Rust | Lang::Script) {
    found.extend(
      line
        .match_indices('!')
        .filter(|&(at, _)| {
          mask[at]
            && line
              .as_bytes()
              .get(at + 1)
              .copied()
              .is_some_and(|b| word(b) || b == b'(')
        })
        .map(|(at, _)| mutant(splice(line, at, 1, ""), "`!` dropped".to_owned())),
    );
  } else if lang == Lang::Python {
    const NOT: &str = "not";
    found.extend(places(line, &mask, NOT).map(|at| {
      let len = if line.as_bytes().get(at + NOT.len()) == Some(&b' ') {
        NOT.len() + 1
      } else {
        NOT.len()
      };
      mutant(splice(line, at, len, ""), "`not` dropped".to_owned())
    }));
  }
  if let Some(text) = dropped_line(lang, line, trimmed) {
    found.push(mutant(text, "line dropped".to_owned()));
  }
  found
}

#[derive(Default)]
pub(super) struct Sample {
  lines: Vec<Vec<Mutant>>,
}

impl Sample {
  pub(super) fn add(&mut self, mut variants: Vec<Mutant>, seed: u64) -> bool {
    if variants.is_empty() {
      return false;
    }
    let turn = usize::try_from(seed % super::count(variants.len())).unwrap_or_default();
    variants.rotate_left(turn);
    variants.truncate(super::MAX_BREAKS);
    variants.reverse();
    self.lines.push(variants);
    self.lines.len() == super::MAX_BREAKS
  }

  pub(super) fn finish(self) -> Vec<Mutant> {
    let mut lines = self.lines;
    let mut picked = Vec::new();
    while picked.len() < super::MAX_BREAKS && lines.iter().any(|breaks| !breaks.is_empty()) {
      for breaks in &mut lines {
        if picked.len() == super::MAX_BREAKS {
          break;
        }
        if let Some(mutant) = breaks.pop() {
          picked.push(mutant);
        }
      }
    }
    picked
  }
}

#[cfg(test)]
#[path = "mutants_tests.rs"]
mod tests;
