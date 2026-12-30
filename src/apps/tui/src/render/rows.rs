use crate::preferences::theme::{Theme, ThemeColor};
use crate::render::glyphs;
use crate::render::style::Style;
use crate::render::width::{str_width, truncate_to_width};
use crate::{Line, Span};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Gutter {
  User,
  Step,
  Text,
  StepQuote,
  ToolQuote,
}

impl Gutter {
  const fn columns(self) -> (usize, usize) {
    match self {
      Gutter::User => (1, 3),
      Gutter::Step | Gutter::StepQuote => (3, 5),
      Gutter::Text => (5, 5),
      Gutter::ToolQuote => (6, 8),
    }
  }

  #[must_use]
  pub const fn mark_col(self) -> usize {
    self.columns().0
  }

  #[must_use]
  pub const fn body_col(self) -> usize {
    self.columns().1
  }

  #[must_use]
  pub fn body_width(self, width: usize) -> usize {
    width.saturating_sub(self.body_col() + 1).max(1)
  }

  const fn has_bar(self) -> bool {
    matches!(self, Gutter::StepQuote | Gutter::ToolQuote)
  }

  #[must_use]
  pub fn lead(self, mark: Option<Span>, theme: &Theme) -> Line {
    match mark {
      Some(mark) if !self.has_bar() => {
        vec![Span::raw(" ".repeat(self.mark_col())), mark, Span::raw(" ")]
      }
      _ => self.hang(theme),
    }
  }

  #[must_use]
  pub fn hang(self, theme: &Theme) -> Line {
    if self.has_bar() {
      vec![
        Span::raw(" ".repeat(self.mark_col())),
        Span::styled(glyphs::QUOTE_BAR, theme.fg_style(ThemeColor::Dim)),
      ]
    } else {
      vec![Span::raw(" ".repeat(self.body_col()))]
    }
  }

  #[must_use]
  pub fn place(
    self,
    mark: Option<Span>,
    body: Vec<Line>,
    theme: &Theme,
    width: usize,
  ) -> Vec<Line> {
    let mut mark = mark;
    body
      .into_iter()
      .map(|line| {
        let mut row = self.lead(mark.take(), theme);
        row.extend(line);
        crate::transcript::chat::pad_to(row, width, Style::default())
      })
      .collect()
  }

  #[must_use]
  pub fn plain_lead(self, mark: &str) -> String {
    if self.has_bar() || mark.is_empty() {
      return self.plain_hang();
    }
    format!("{}{mark} ", " ".repeat(self.mark_col()))
  }

  #[must_use]
  pub fn plain_hang(self) -> String {
    if self.has_bar() {
      format!("{}{}", " ".repeat(self.mark_col()), glyphs::QUOTE_BAR)
    } else {
      " ".repeat(self.body_col())
    }
  }
}

pub const THINKING_LABEL: &str = "thinking";

pub const THINKING_SUMMARY_MAX: usize = 96;

#[must_use]
pub fn thinking_summary(thinking: &str, width: usize) -> String {
  let lead = format!(
    "{}{THINKING_LABEL}:",
    Gutter::Step.plain_lead(glyphs::MARK_THINKING)
  );
  let room = width
    .saturating_sub(str_width(&lead) + 2)
    .min(THINKING_SUMMARY_MAX);
  let sentence = first_sentence(thinking);
  if sentence.is_empty() || room == 0 {
    return lead;
  }
  format!(
    "{lead} {}",
    truncate_to_width(&sentence, room, glyphs::ELLIPSIS)
  )
}

fn first_sentence(thinking: &str) -> String {
  let mut text = String::new();
  for line in thinking
    .lines()
    .map(str::trim)
    .skip_while(|line| line.is_empty())
  {
    if line.is_empty() {
      break;
    }
    for word in line.split_whitespace() {
      let word = word.replace("**", "").replace('`', "");
      if word.is_empty() {
        continue;
      }
      if !text.is_empty() {
        text.push(' ');
      }
      text.push_str(&word);
      if ends_sentence(&word) {
        return text;
      }
    }
  }
  text
}

fn ends_sentence(word: &str) -> bool {
  matches!(
    word
      .trim_end_matches(['"', '\'', ')', ']', '\u{201d}', '\u{2019}'])
      .chars()
      .next_back(),
    Some('.' | '!' | '?')
  )
}
