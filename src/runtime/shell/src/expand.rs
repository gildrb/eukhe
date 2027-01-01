use std::borrow::Cow;
use std::collections::BTreeMap;
use std::path::Path;

use crate::parse::{is_glob_meta, Part, Quoting, Word};

pub(crate) struct Scope<'a> {
  pub vars: &'a BTreeMap<String, String>,
  pub status: i32,
  pub cwd: &'a Path,
}

#[derive(Clone, Copy)]
pub(crate) struct Budget {
  fields: usize,
  bytes: usize,
}

impl Default for Budget {
  fn default() -> Self {
    Self {
      fields: 32_768,
      bytes: 2 * 1024 * 1024,
    }
  }
}

#[derive(Debug, thiserror::Error)]
#[error("shell expansion exceeds 32768 fields or 2 MiB; narrow wildcards or split the script")]
pub(crate) struct TooLarge;

impl Budget {
  pub(crate) fn charge(&mut self, bytes: usize) -> Result<(), TooLarge> {
    self.fields = self.fields.checked_sub(1).ok_or(TooLarge)?;
    self.bytes = self.bytes.checked_sub(bytes).ok_or(TooLarge)?;
    Ok(())
  }
}

#[derive(Default)]
struct Field {
  text: String,
  pattern: String,
  glob: bool,
}

impl Field {
  fn push(&mut self, c: char, quoting: Quoting) {
    self.text.push(c);
    let meta = is_glob_meta(c);
    self.glob |= quoting == Quoting::Bare && meta;
    if matches!(c, '{' | '}' | '\\' | ',')
      || (quoting == Quoting::Quoted && (meta || matches!(c, ']' | '!')))
    {
      self.pattern.push('\\');
    }
    self.pattern.push(c);
  }

  fn finish(self, cwd: &Path, budget: &mut Budget, argv: &mut Vec<String>) -> Result<(), TooLarge> {
    if self.glob {
      let matches = glob(cwd, &self.text, &self.pattern, *budget)?;
      if !matches.is_empty() {
        for path in matches {
          budget.charge(path.len())?;
          argv.push(path);
        }
        return Ok(());
      }
    }
    budget.charge(self.text.len())?;
    argv.push(self.text);
    Ok(())
  }
}

impl Scope<'_> {
  fn resolve<'a>(&'a self, part: &'a Part) -> (Cow<'a, str>, Option<Quoting>) {
    match part {
      Part::Lit { text, quoting } => (Cow::Borrowed(text), Some(*quoting)),
      Part::Var { name, quoting } => (
        Cow::Borrowed(self.vars.get(name).map_or("", String::as_str)),
        (*quoting == Quoting::Quoted).then_some(*quoting),
      ),
      Part::Status { quoting } => (Cow::Owned(self.status.to_string()), Some(*quoting)),
      Part::Tilde => (
        Cow::Borrowed(self.vars.get("HOME").map_or("~", String::as_str)),
        Some(Quoting::Quoted),
      ),
    }
  }

  pub(crate) fn text(
    &self,
    word: &Word,
    budget: &mut Budget,
    prefix: usize,
  ) -> Result<String, TooLarge> {
    budget.charge(prefix)?;
    let mut text = String::new();
    for part in &word.parts {
      let value = self.resolve(part).0;
      budget.bytes = budget.bytes.checked_sub(value.len()).ok_or(TooLarge)?;
      text.push_str(&value);
    }
    Ok(text)
  }

  pub(crate) fn fields(
    &self,
    words: &[Word],
    budget: &mut Budget,
  ) -> Result<Vec<String>, TooLarge> {
    let mut argv = Vec::new();
    for word in words {
      let mut field = None;
      for part in &word.parts {
        let (value, quoting) = self.resolve(part);
        if quoting.is_some() {
          field.get_or_insert_with(Field::default);
        }
        for c in value.chars() {
          if quoting.is_none() && matches!(c, ' ' | '\t' | '\n') {
            if let Some(done) = field.take() {
              done.finish(self.cwd, budget, &mut argv)?;
            }
          } else {
            let current = field.get_or_insert_with(Field::default);
            if current.text.len() + c.len_utf8() > budget.bytes {
              return Err(TooLarge);
            }
            current.push(c, quoting.unwrap_or(Quoting::Bare));
          }
        }
      }
      if let Some(done) = field {
        done.finish(self.cwd, budget, &mut argv)?;
      }
    }
    Ok(argv)
  }
}

fn has_meta(pattern: &str) -> bool {
  let mut chars = pattern.chars();
  while let Some(c) = chars.next() {
    if c == '\\' {
      chars.next();
    } else if is_glob_meta(c) {
      return true;
    }
  }
  false
}

fn join(base: &str, name: &str, budget: &mut Budget) -> Result<String, TooLarge> {
  let separator = if base.is_empty() || base.ends_with('/') {
    ""
  } else {
    "/"
  };
  budget.charge(base.len() + separator.len() + name.len())?;
  Ok(format!("{base}{separator}{name}"))
}

fn glob(cwd: &Path, text: &str, pattern: &str, budget: Budget) -> Result<Vec<String>, TooLarge> {
  let mut bases = vec![String::new()];
  for (at, (literal, segment)) in text.split('/').zip(pattern.split('/')).enumerate() {
    if at == 0 && literal.is_empty() {
      bases = vec!["/".to_string()];
      continue;
    }
    let mut remaining = budget;
    if !has_meta(segment) {
      for base in &mut bases {
        *base = join(base, literal, &mut remaining)?;
      }
      continue;
    }
    let Ok(matcher) = globset::GlobBuilder::new(segment)
      .literal_separator(true)
      .backslash_escape(true)
      .build()
      .map(|glob| glob.compile_matcher())
    else {
      return Ok(Vec::new());
    };
    let mut next = Vec::new();
    for base in &bases {
      let dir = cwd.join(if base.is_empty() { "." } else { base });
      let Ok(entries) = std::fs::read_dir(dir) else {
        continue;
      };
      for entry in entries.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if (!name.starts_with('.') || literal.starts_with('.')) && matcher.is_match(name.as_ref()) {
          next.push(join(base, &name, &mut remaining)?);
        }
      }
    }
    bases = next;
  }
  bases.retain(|path| cwd.join(path).symlink_metadata().is_ok());
  bases.sort_unstable();
  Ok(bases)
}

#[cfg(test)]
#[path = "expand_tests.rs"]
mod tests;
