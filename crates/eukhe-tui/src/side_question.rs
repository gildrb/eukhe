use crate::theme::{Theme, ThemeBg, ThemeColor};
use crate::width::wrap_text;

#[derive(Debug, Clone, PartialEq)]
pub struct SideQuestionTurn {
  pub id: String,
  pub question: String,
  pub answer: String,
  pub status: TurnStatus,
  pub error_message: Option<String>,
  pub local: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TurnStatus {
  Running,
  Complete,
  Cancelled,
  Error,
  Unrecognized,
}

impl TurnStatus {
  #[must_use]
  pub fn parse(status: &str) -> Self {
    match status {
      "running" => Self::Running,
      "complete" => Self::Complete,
      "cancelled" => Self::Cancelled,
      "error" => Self::Error,
      _ => Self::Unrecognized,
    }
  }
}

#[must_use]
pub fn turn_seeds_follow_up(turn: &SideQuestionTurn) -> bool {
  !turn.local && !turn.answer.is_empty()
}

#[derive(Debug, Clone, PartialEq)]
pub struct PaneBash {
  pub command: String,
  pub output: String,
  pub run: crate::bash_card::BashRun,
  /// The `!!` variant (TS `excludeFromContext` picks the card's color
  /// key, so the pane card's border renders dim).
  pub excluded: bool,
}

impl PaneBash {
  #[must_use]
  pub fn new_running(command: &str, excluded: bool) -> Self {
    Self {
      command: command.to_string(),
      output: String::new(),
      run: crate::bash_card::BashRun::Running,
      excluded,
    }
  }

  /// Consuming transition: append one raw output chunk.
  #[must_use]
  pub fn append_output(mut self, chunk: &str) -> Self {
    self.output.push_str(chunk);
    self
  }

  /// Consuming transition: the run settled. Only a running run transitions.
  #[must_use]
  pub fn complete(
    mut self,
    exit_code: Option<i64>,
    cancelled: bool,
    omitted: Option<eukhe_types::output::OmittedOutput>,
    artifact: Option<String>,
  ) -> Self {
    self.run = self.run.complete(exit_code, cancelled, omitted, artifact);
    self
  }

  /// Consuming transition: the run failed. Only a running run transitions.
  #[must_use]
  pub fn fail(mut self, message: &str) -> Self {
    self.run = self.run.fail(message);
    self
  }

  /// Whether the run is still going.
  #[must_use]
  pub fn is_running(&self) -> bool {
    self.run.is_running()
  }

  /// The card the pane renders (TS `addBash` appends the same
  /// `BashExecutionComponent` the main thread mounts, so the pane's
  /// rows come from the shared card renderer).
  #[must_use]
  pub fn execution_card(&self) -> crate::bash_card::BashExecutionCard {
    crate::bash_card::BashExecutionCard {
      id: String::new(),
      command: self.command.clone(),
      excluded: self.excluded,
      output: String::new(),
      run: self.run.clone(),
      suppress_leading_space: false,
    }
    .append_output(&self.output)
  }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct SideQuestionPane {
  pub turns: Vec<SideQuestionTurn>,
  pub bash: Option<PaneBash>,
  pub extra_seeds: Vec<(String, String)>,
  pub expanded: bool,
}

const PADDING_X: usize = 2;

impl SideQuestionPane {
  #[must_use]
  pub fn seed_turns(&self) -> Vec<(String, String)> {
    self
      .turns
      .iter()
      .filter(|turn| turn_seeds_follow_up(turn))
      .map(|turn| (turn.question.clone(), turn.answer.clone()))
      .chain(self.extra_seeds.iter().cloned())
      .collect()
  }

  #[must_use]
  pub fn running(&self) -> bool {
    self
      .turns
      .iter()
      .any(|turn| turn.status == TurnStatus::Running)
      || self.bash.as_ref().is_some_and(PaneBash::is_running)
  }

  pub fn upsert(&mut self, turn: SideQuestionTurn) {
    if let Some(existing) = self
      .turns
      .iter_mut()
      .find(|existing| existing.id == turn.id)
    {
      *existing = turn;
    } else {
      self.turns.push(turn);
    }
  }

  #[must_use]
  pub fn active_turn(&self) -> Option<&SideQuestionTurn> {
    self
      .turns
      .iter()
      .rev()
      .find(|turn| turn.status == TurnStatus::Running && !turn.local)
  }

  #[must_use]
  pub fn render(
    &self,
    theme: &Theme,
    frame: usize,
    expanded: bool,
    cancel_hint: &str,
    width: usize,
  ) -> Vec<crate::Line> {
    let bg = theme.bg_style(ThemeBg::ToolPanelBg);
    let user_text = theme.fg_style(ThemeColor::UserMessageText);
    let accent = theme.fg_style(ThemeColor::Accent);
    let dim = theme.fg_style(ThemeColor::Dim);
    let error = theme.fg_style(ThemeColor::Error);
    let blank = || vec![crate::Span::styled(" ".repeat(width.max(1)), bg)];
    let surface = |line: crate::Line| -> crate::Line {
      let used = crate::width::line_width(&line);
      let mut line = line;
      for span in &mut line {
        span.style = span.style.patch(bg);
      }
      line.push(crate::Span::styled(
        " ".repeat(width.saturating_sub(used)),
        bg,
      ));
      line
    };
    let mut rows: Vec<crate::Line> = vec![blank()];
    for (index, turn) in self.turns.iter().enumerate() {
      if index > 0 {
        rows.extend(render_bubble(&turn.question, theme, width));
      } else {
        let mut line: crate::Line = Vec::new();
        line.push(crate::Span::styled(" ".repeat(PADDING_X), bg));
        line.push(crate::Span::styled("/btw".to_string(), accent));
        line.push(crate::Span::styled("  ".to_string(), bg));
        line.push(crate::Span::styled(turn.question.clone(), user_text));
        for wrapped in wrap_row(&line, width) {
          rows.push(surface(wrapped));
        }
      }
      rows.push(blank());
      let mut style = crate::markdown::MarkdownStyle::from_theme(theme);
      style.body = theme.fg_style(ThemeColor::UserMessageText);
      let content_width = width.saturating_sub(PADDING_X).max(1);
      let mut rendered = if turn.answer.is_empty() {
        Vec::new()
      } else {
        crate::markdown::render_markdown(&turn.answer, content_width, &style)
      };
      if let Some(message) = &turn.error_message {
        rendered.push(vec![crate::Span::styled(message.clone(), error)]);
      }
      if rendered.is_empty() {
        let text = match turn.status {
          TurnStatus::Cancelled => "Cancelled",
          TurnStatus::Complete => "No response",
          TurnStatus::Running | TurnStatus::Error | TurnStatus::Unrecognized => "Thinking...",
        };
        rendered.push(vec![crate::Span::styled(text, user_text)]);
      }
      for line in rendered {
        let padded: crate::Line = std::iter::once(crate::Span::styled(" ".repeat(PADDING_X), bg))
          .chain(line)
          .collect();
        for wrapped in wrap_row(&padded, width) {
          rows.push(surface(wrapped));
        }
      }
      rows.push(blank());
    }
    if let Some(bash) = &self.bash {
      rows.push(blank());
      let card = bash.execution_card();
      for row in
        crate::bash_card::render_bash_execution(&card, frame, expanded, cancel_hint, theme, width)
      {
        rows.push(surface(row));
      }
      rows.push(blank());
    }
    let hint = if self.running() {
      "esc to cancel and return to session"
    } else {
      "reply to follow up - esc to return to session"
    };
    rows.push(surface(vec![
      crate::Span::styled(" ".repeat(PADDING_X), bg),
      crate::Span::styled(hint.to_string(), dim),
    ]));
    rows.push(blank());
    rows
  }
}

fn wrap_row(line: &crate::Line, width: usize) -> Vec<crate::Line> {
  let used = crate::width::line_width(line);
  if used <= width || width == 0 {
    return vec![line.clone()];
  }
  let plain: String = line.iter().map(|span| span.content.as_str()).collect();
  let wrapped = wrap_text(&plain, width);
  let style = line
    .iter()
    .map(|span| span.style)
    .reduce(crate::style::Style::patch)
    .unwrap_or_default();
  wrapped
    .into_iter()
    .map(|segments| {
      segments
        .into_iter()
        .map(|span| crate::Span {
          content: span.content,
          style,
        })
        .collect()
    })
    .collect()
}

fn render_bubble(text: &str, theme: &Theme, width: usize) -> Vec<crate::Line> {
  let bg = theme.bg_style(ThemeBg::UserMessageBg);
  let text_style = theme.fg_style(ThemeColor::UserMessageText);
  let content_width = width.saturating_sub(PADDING_X * 2).max(1);
  let mut rows: Vec<crate::Line> = vec![vec![crate::Span::styled(" ".repeat(width.max(1)), bg)]];
  let wrapped = wrap_text(text, content_width);
  if wrapped.is_empty() {
    rows.push(vec![crate::Span::styled(" ".repeat(width.max(1)), bg)]);
  }
  for line in wrapped {
    let mut row: crate::Line = vec![crate::Span::styled(" ".repeat(PADDING_X), bg)];
    let mut segments = line;
    for span in &mut segments {
      span.style = span.style.patch(text_style);
    }
    row.extend(segments);
    let used = crate::width::line_width(&row);
    row.push(crate::Span::styled(
      " ".repeat(width.saturating_sub(used)),
      bg,
    ));
    rows.push(row);
  }
  rows.push(vec![crate::Span::styled(" ".repeat(width.max(1)), bg)]);
  rows
}

#[cfg(test)]
#[path = "side_question_tests.rs"]
mod tests;
