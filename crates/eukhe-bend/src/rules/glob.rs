use std::fmt;

use crate::wire::{Reader, WireError, Writer};
use crate::{Entry, Error};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct GlobOptions {
  pub literal_separator: bool,
  pub case_insensitive: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GlobErrorKind {
  UnclosedClass,
  InvalidRange(char, char),
  UnopenedAlternates,
  UnclosedAlternates,
  DanglingEscape,
}

impl fmt::Display for GlobErrorKind {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::UnclosedClass => f.write_str("unclosed character class; missing ']'"),
      Self::InvalidRange(lo, hi) => write!(f, "invalid range; '{lo}' > '{hi}'"),
      Self::UnopenedAlternates => {
        f.write_str("unopened alternate group; missing '{' (maybe escape '}' with '[}]'?)")
      }
      Self::UnclosedAlternates => {
        f.write_str("unclosed alternate group; missing '}' (maybe escape '{' with '[{]'?)")
      }
      Self::DanglingEscape => f.write_str("dangling '\\'"),
    }
  }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GlobError {
  pub glob: String,
  pub kind: GlobErrorKind,
}

impl fmt::Display for GlobError {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    write!(f, "error parsing glob '{}': {}", self.glob, self.kind)
  }
}

impl std::error::Error for GlobError {}

fn read_char(reader: &mut Reader<'_>) -> Result<char, WireError> {
  let code = reader.u32()?;
  char::from_u32(code).ok_or(WireError::malformed("a char code"))
}

/// # Errors
pub fn check(pattern: &str) -> Result<Result<(), GlobError>, Error> {
  Entry::Glob.query(Writer::new().tag(0).str(pattern), |reader| {
    Ok(if reader.maybe()? {
      let kind = match reader.tag_of(5, "a glob error")? {
        0 => GlobErrorKind::UnclosedClass,
        1 => {
          let lo = read_char(reader)?;
          let hi = read_char(reader)?;
          GlobErrorKind::InvalidRange(lo, hi)
        }
        2 => GlobErrorKind::UnopenedAlternates,
        3 => GlobErrorKind::UnclosedAlternates,
        _ => GlobErrorKind::DanglingEscape,
      };
      Err(GlobError {
        glob: pattern.to_owned(),
        kind,
      })
    } else {
      Ok(())
    })
  })
}

/// # Errors
pub fn match_groups<P: AsRef<str>, T: AsRef<str>>(
  options: GlobOptions,
  patterns: &[P],
  groups: &[impl AsRef<[T]>],
) -> Result<Vec<bool>, Error> {
  let mut writer = list_header(1, options);
  writer.list(patterns, |w, pattern| {
    w.str(pattern.as_ref());
  });
  write_groups(&mut writer, groups);
  group_answers(writer, groups)
}

/// # Errors
pub fn match_rules<P: AsRef<str>, T: AsRef<str>>(
  options: GlobOptions,
  rules: &[Vec<P>],
  texts: &[T],
) -> Result<Vec<bool>, Error> {
  let mut writer = list_header(3, options);
  write_groups(&mut writer, rules);
  writer.list(texts, |w, text| {
    w.str(text.as_ref());
  });
  group_answers(writer, rules)
}

fn list_header(tag: u32, options: GlobOptions) -> Writer {
  let mut writer = Writer::new();
  writer
    .tag(tag)
    .bool(options.literal_separator)
    .bool(options.case_insensitive);
  writer
}

fn write_groups<T: AsRef<str>>(writer: &mut Writer, groups: &[impl AsRef<[T]>]) {
  writer.count(groups.iter().map(|group| group.as_ref().len()).sum());
  for text in groups.iter().flat_map(AsRef::as_ref) {
    writer.str(text.as_ref());
  }
}

fn group_answers<T>(mut writer: Writer, groups: &[impl AsRef<[T]>]) -> Result<Vec<bool>, Error> {
  writer.list(groups, |w, group| {
    w.count(group.as_ref().len());
  });
  Entry::Glob.query(&mut writer, read_answers)
}

fn read_answers(reader: &mut Reader<'_>) -> Result<Vec<bool>, WireError> {
  reader.list(Reader::bool)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IgnoreRule {
  Glob {
    pattern: String,
    anchored: bool,
    negated: bool,
    dir_only: bool,
  },
  Everything {
    prefix: String,
  },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IgnoreEntry<'a> {
  pub path: &'a str,
  pub is_dir: bool,
}

/// # Errors
pub fn ignored(rules: &[IgnoreRule], entries: &[IgnoreEntry<'_>]) -> Result<Vec<bool>, Error> {
  let mut writer = Writer::new();
  writer.tag(4).count(rules.len());
  for rule in rules {
    match rule {
      IgnoreRule::Glob { pattern, .. } => writer.str(pattern),
      IgnoreRule::Everything { prefix } => writer.str(prefix),
    };
  }
  writer.list(rules, |w, rule| {
    let code = match rule {
      IgnoreRule::Glob {
        anchored,
        negated,
        dir_only,
        ..
      } => u64::from(*anchored) + 2 * u64::from(*negated) + 4 * u64::from(*dir_only),
      IgnoreRule::Everything { .. } => 8,
    };
    w.nat(code);
  });
  writer.list(entries, |w, entry| {
    let path = entry.path.strip_suffix('/').unwrap_or(entry.path);
    if entry.is_dir {
      w.str(&format!("{path}/"));
    } else {
      w.str(path);
    }
  });
  Entry::Glob.query(&mut writer, read_answers)
}

/// # Errors
pub fn matches_any<P: AsRef<str>, T: AsRef<str>>(
  options: GlobOptions,
  patterns: &[P],
  texts: &[T],
) -> Result<bool, Error> {
  Ok(match_groups(options, patterns, &[texts])?.contains(&true))
}

/// # Errors
pub fn model_allowed<P: AsRef<str>>(selector: &str, patterns: &[P]) -> Result<bool, Error> {
  let mut writer = Writer::new();
  writer.tag(2).str(selector).count(patterns.len());
  for pattern in patterns {
    writer.str(pattern.as_ref());
  }
  Entry::Glob.query(&mut writer, crate::wire::read_bool)
}

#[cfg(test)]
mod tests {
  use super::*;

  const SEP: GlobOptions = GlobOptions {
    literal_separator: true,
    case_insensitive: false,
  };

  #[test]
  fn the_core_matches_globs() {
    let groups = vec![
      vec!["src/main.rs"],
      vec!["main.rs"],
      vec!["a/b/c.md"],
      vec!["é"],
      vec!["README.MD", "x"],
    ];
    let answers =
      match_groups(SEP, &["*.rs", "**/*.md", "??", "[a"], &groups).expect("the core answers");
    assert_eq!(answers, [false, true, true, true, false]);
    let folded = GlobOptions {
      literal_separator: true,
      case_insensitive: true,
    };
    assert!(matches_any(folded, &["*.md"], &["README.MD"]).expect("the core answers"));
  }

  #[test]
  fn the_core_refuses_patterns_as_globset() {
    let errors = ["a[", "[z-a]", "a}", "{a", "a\\", "a/**/*.rs"]
      .map(|pattern| check(pattern).expect("the core answers").err());
    assert_eq!(
      errors.clone().map(|error| error.map(|error| error.kind)),
      [
        Some(GlobErrorKind::UnclosedClass),
        Some(GlobErrorKind::InvalidRange('z', 'a')),
        Some(GlobErrorKind::UnopenedAlternates),
        Some(GlobErrorKind::UnclosedAlternates),
        Some(GlobErrorKind::DanglingEscape),
        None,
      ]
    );
    assert_eq!(
      errors[1].as_ref().map(ToString::to_string).as_deref(),
      Some("error parsing glob '[z-a]': invalid range; 'z' > 'a'")
    );
  }

  #[test]
  fn the_core_decides_the_model_allowlist() {
    let selector = "openrouter/openai/gpt-5.4";
    let verdicts = [
      &["openai/gpt-5.4"][..],
      &["gpt-5.4"],
      &["openrouter/*"],
      &["  openai/*  "],
      &["  "],
      &["["],
      &[],
    ]
    .map(|patterns| model_allowed(selector, patterns).expect("the core answers"));
    assert_eq!(verdicts, [true, false, true, true, false, false, false]);
  }

  #[test]
  fn the_core_decides_rules_and_ignore_rules() {
    let folded = GlobOptions {
      literal_separator: true,
      case_insensitive: true,
    };
    let rules = [vec!["gpt-*", "x"], vec!["claude-*"]];
    assert_eq!(
      match_rules(folded, &rules, &["openai/GPT-5", "GPT-5"]).expect("the core answers"),
      [true, false]
    );
    let glob = |pattern: &str, anchored, negated, dir_only| IgnoreRule::Glob {
      pattern: pattern.to_owned(),
      anchored,
      negated,
      dir_only,
    };
    let rules = [
      glob("venv", false, false, false),
      glob("build", false, false, true),
      glob("keep", false, true, false),
      IgnoreRule::Everything {
        prefix: "sub/".to_owned(),
      },
    ];
    let entry = |path, is_dir| IgnoreEntry { path, is_dir };
    let entries = [
      entry("a/venv", true),
      entry("build", false),
      entry("build", true),
      entry("keep", false),
      entry("sub/x", false),
    ];
    assert_eq!(
      ignored(&rules, &entries).expect("the core answers"),
      [true, false, true, false, true]
    );
  }
}
