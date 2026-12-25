use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
  Set { id: String, value: String },
  Toggle { id: String },
  Alias { name: String, body: Vec<Command> },
  Bind { key: String, body: Vec<Command> },
  Action { id: String },
  Run { alias: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ParseErrorKind {
  UnclosedQuote,
  Missing {
    command: &'static str,
    word: &'static str,
  },
  Extra {
    command: String,
    word: String,
  },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseError {
  pub line: usize,
  pub kind: ParseErrorKind,
}

impl fmt::Display for ParseError {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    let line = self.line;
    match &self.kind {
      ParseErrorKind::UnclosedQuote => write!(f, "line {line}: a quote is not closed"),
      ParseErrorKind::Missing { command, word } => {
        write!(f, "line {line}: `{command}` needs a {word}")
      }
      ParseErrorKind::Extra { command, word } => {
        write!(f, "line {line}: `{command}` does not take `{word}`")
      }
    }
  }
}

impl std::error::Error for ParseError {}

enum Token {
  Word(String),
  End,
}

fn tokens(line: &str) -> Result<Vec<Token>, ParseErrorKind> {
  let mut out = Vec::new();
  let mut chars = line.chars().peekable();
  while let Some(&c) = chars.peek() {
    if c == ';' {
      chars.next();
      out.push(Token::End);
    } else if c.is_whitespace() {
      chars.next();
    } else if c == '"' {
      chars.next();
      let mut word = String::new();
      loop {
        match chars.next() {
          None => return Err(ParseErrorKind::UnclosedQuote),
          Some('"') => break,
          Some('\\') => match chars.next() {
            Some(escaped @ ('"' | '\\')) => word.push(escaped),
            Some(other) => {
              word.push('\\');
              word.push(other);
            }
            None => return Err(ParseErrorKind::UnclosedQuote),
          },
          Some(other) => word.push(other),
        }
      }
      out.push(Token::Word(word));
    } else {
      let mut word = String::new();
      while let Some(&c) = chars.peek() {
        if c.is_whitespace() || c == ';' || c == '"' {
          break;
        }
        word.push(c);
        chars.next();
      }
      out.push(Token::Word(word));
    }
  }
  Ok(out)
}

fn command(words: Vec<String>) -> Result<Command, ParseErrorKind> {
  let mut words = words.into_iter();
  let Some(head) = words.next() else {
    return Err(ParseErrorKind::Missing {
      command: "",
      word: "command",
    });
  };
  let mut take = |command: &'static str, word: &'static str| {
    words
      .next()
      .ok_or(ParseErrorKind::Missing { command, word })
  };
  let parsed = match head.as_str() {
    "set" => Command::Set {
      id: take("set", "cvar id")?,
      value: take("set", "value")?,
    },
    "toggle" => Command::Toggle {
      id: take("toggle", "cvar id")?,
    },
    "alias" => Command::Alias {
      name: take("alias", "name")?,
      body: parse_list(&take("alias", "command list")?)?,
    },
    "bind" => Command::Bind {
      key: take("bind", "key")?,
      body: parse_list(&take("bind", "command list")?)?,
    },
    "action" => Command::Action {
      id: take("action", "action id")?,
    },
    _ => Command::Run {
      alias: head.clone(),
    },
  };
  if let Some(word) = words.next() {
    Err(ParseErrorKind::Extra {
      command: head,
      word,
    })
  } else {
    Ok(parsed)
  }
}

/// # Errors
pub fn parse_list(text: &str) -> Result<Vec<Command>, ParseErrorKind> {
  let mut commands = Vec::new();
  let mut words = Vec::new();
  for token in tokens(text)? {
    match token {
      Token::Word(word) => words.push(word),
      Token::End => {
        if !words.is_empty() {
          commands.push(command(std::mem::take(&mut words))?);
        }
      }
    }
  }
  if !words.is_empty() {
    commands.push(command(words)?);
  }
  Ok(commands)
}

#[must_use]
pub fn parse_script(text: &str) -> (Vec<Command>, Vec<ParseError>) {
  let mut commands = Vec::new();
  let mut errors = Vec::new();
  for (at, line) in text.lines().enumerate() {
    let trimmed = line.trim_start();
    if trimmed.starts_with('#') || trimmed.starts_with("//") {
      continue;
    }
    (parse_list(line)).map_or_else(
      |kind| errors.push(ParseError { line: at + 1, kind }),
      |parsed| commands.extend(parsed),
    );
  }
  (commands, errors)
}

fn word(text: &str) -> String {
  if !text.is_empty()
    && !text
      .chars()
      .any(|c| c.is_whitespace() || matches!(c, ';' | '"' | '\\'))
  {
    return text.to_string();
  }
  let mut quoted = String::with_capacity(text.len() + 2);
  quoted.push('"');
  for c in text.chars() {
    if matches!(c, '"' | '\\') {
      quoted.push('\\');
    }
    quoted.push(c);
  }
  quoted.push('"');
  quoted
}

#[must_use]
pub fn render_list(commands: &[Command]) -> String {
  use std::fmt::Write;
  let mut out = String::new();
  for (index, command) in commands.iter().enumerate() {
    if index > 0 {
      out.push_str("; ");
    }
    let _ = write!(&mut out, "{command}");
  }
  out
}

impl fmt::Display for Command {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Command::Set { id, value } => write!(f, "set {} {}", word(id), word(value)),
      Command::Toggle { id } => write!(f, "toggle {}", word(id)),
      Command::Alias { name, body } => {
        write!(f, "alias {} {}", word(name), word(&render_list(body)))
      }
      Command::Bind { key, body } => {
        write!(f, "bind {} {}", word(key), word(&render_list(body)))
      }
      Command::Action { id } => write!(f, "action {}", word(id)),
      Command::Run { alias } => f.write_str(&word(alias)),
    }
  }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Aliases(Vec<(String, Vec<Command>)>);

impl Aliases {
  pub fn define(&mut self, name: String, body: Vec<Command>) {
    if let Some((_, old)) = self.0.iter_mut().find(|(known, _)| *known == name) {
      *old = body;
    } else {
      self.0.push((name, body));
    }
  }

  #[must_use]
  pub fn body(&self, name: &str) -> Option<&[Command]> {
    self
      .0
      .iter()
      .find(|(known, _)| known == name)
      .map(|(_, body)| body.as_slice())
  }

  pub fn iter(&self) -> impl Iterator<Item = (&str, &[Command])> {
    self
      .0
      .iter()
      .map(|(name, body)| (name.as_str(), body.as_slice()))
  }

  #[must_use]
  pub fn len(&self) -> usize {
    self.0.len()
  }

  #[must_use]
  pub fn is_empty(&self) -> bool {
    self.0.is_empty()
  }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExpandError {
  Cycle { alias: String },
  Unknown { alias: String },
}

impl fmt::Display for ExpandError {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      ExpandError::Cycle { alias } => write!(f, "alias `{alias}` runs itself (a cycle)"),
      ExpandError::Unknown { alias } => write!(f, "no alias `{alias}`"),
    }
  }
}

impl std::error::Error for ExpandError {}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Binds(Vec<(String, Vec<Command>)>);

impl Binds {
  pub fn push(&mut self, key: String, body: Vec<Command>) {
    self.0.push((key, body));
  }

  pub fn iter(&self) -> impl Iterator<Item = (&str, &[Command])> {
    self
      .0
      .iter()
      .map(|(key, body)| (key.as_str(), body.as_slice()))
  }
}

#[cfg(test)]
mod tests;
