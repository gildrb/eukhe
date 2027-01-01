use crate::input::bash_bang::TAIL_MAX_BYTES;
use crate::preferences::theme::{Theme, ThemeColor};
use crate::render::style::Style;
use crate::render::width::wrap_text;
use crate::transcript::error_summary::strip_ansi;
use crate::{Line, Span};

const PREVIEW_LINES: usize = 20;
const TAIL_WINDOW: usize = TAIL_MAX_BYTES + 1;
const TAIL_SLACK: usize = 8 * 1024;

fn tail_start(output: &str) -> usize {
  output.floor_char_boundary(output.len().saturating_sub(TAIL_WINDOW))
}

#[derive(Debug, Clone, PartialEq)]
pub enum BashRun {
  Running,
  Complete {
    exit_code: Option<i64>,
    omitted: Option<eukhe_types::output::OmittedOutput>,
    artifact: Option<String>,
  },
  Cancelled {
    exit_code: Option<i64>,
    omitted: Option<eukhe_types::output::OmittedOutput>,
    artifact: Option<String>,
  },
  Failed {
    message: String,
  },
}

impl BashRun {
  #[must_use]
  pub(crate) fn complete(
    self,
    exit_code: Option<i64>,
    cancelled: bool,
    omitted: Option<eukhe_types::output::OmittedOutput>,
    artifact: Option<String>,
  ) -> Self {
    match self {
      Self::Running => {
        if cancelled {
          Self::Cancelled {
            exit_code,
            omitted,
            artifact,
          }
        } else {
          Self::Complete {
            exit_code,
            omitted,
            artifact,
          }
        }
      }
      Self::Complete {
        exit_code: kept_code,
        omitted: kept_omitted,
        artifact: kept_artifact,
      } => Self::Complete {
        exit_code: kept_code,
        omitted: kept_omitted,
        artifact: kept_artifact,
      },
      Self::Cancelled {
        exit_code: kept_code,
        omitted: kept_omitted,
        artifact: kept_artifact,
      } => Self::Cancelled {
        exit_code: kept_code,
        omitted: kept_omitted,
        artifact: kept_artifact,
      },
      Self::Failed { message } => Self::Failed { message },
    }
  }

  #[must_use]
  pub(crate) fn fail(self, message: &str) -> Self {
    match self {
      Self::Running => Self::Failed {
        message: message.to_string(),
      },
      Self::Complete {
        exit_code,
        omitted,
        artifact,
      } => Self::Complete {
        exit_code,
        omitted,
        artifact,
      },
      Self::Cancelled {
        exit_code,
        omitted,
        artifact,
      } => Self::Cancelled {
        exit_code,
        omitted,
        artifact,
      },
      Self::Failed { message: kept } => Self::Failed { message: kept },
    }
  }

  #[must_use]
  pub fn is_running(&self) -> bool {
    match self {
      Self::Running => true,
      Self::Complete { .. } | Self::Cancelled { .. } | Self::Failed { .. } => false,
    }
  }
}

#[derive(Debug, Clone, PartialEq)]
pub struct BashExecutionCard {
  pub id: String,
  pub command: String,
  pub excluded: bool,
  pub output: String,
  pub run: BashRun,
  pub suppress_leading_space: bool,
}

impl Default for BashExecutionCard {
  fn default() -> Self {
    Self::new_running("", "", false)
  }
}

impl BashExecutionCard {
  #[must_use]
  pub fn new_running(id: &str, command: &str, excluded: bool) -> Self {
    Self {
      id: id.to_string(),
      command: command.to_string(),
      excluded,
      output: String::new(),
      run: BashRun::Running,
      suppress_leading_space: false,
    }
  }

  #[must_use]
  pub fn settled(command: &str, excluded: bool) -> Self {
    Self::new_running("", command, excluded).complete(None, false, None, None)
  }

  #[must_use]
  pub fn append_output(mut self, chunk: &str) -> Self {
    let stripped;
    let mut clean = chunk;
    if chunk.contains('\x1b') {
      stripped = strip_ansi(chunk);
      clean = &stripped;
    }
    let normalized;
    if clean.contains('\r') {
      normalized = clean.replace("\r\n", "\n").replace('\r', "\n");
      clean = &normalized;
    }
    if clean.len() >= TAIL_WINDOW {
      self.output.clear();
      clean = &clean[tail_start(clean)..];
    } else if self.output.len() + clean.len() > TAIL_WINDOW + TAIL_SLACK {
      let keep = TAIL_WINDOW - clean.len();
      let start = self.output.floor_char_boundary(self.output.len() - keep);
      self.output.drain(..start);
    }
    self.output.push_str(clean);
    self
  }

  #[must_use]
  pub fn complete(
    mut self,
    exit_code: Option<i64>,
    cancelled: bool,
    omitted: Option<eukhe_types::output::OmittedOutput>,
    artifact: Option<String>,
  ) -> Self {
    self.output.drain(..tail_start(&self.output));
    self.run = self.run.complete(exit_code, cancelled, omitted, artifact);
    self
  }

  #[must_use]
  pub fn fail(mut self, message: &str) -> Self {
    self.output.drain(..tail_start(&self.output));
    self.run = self.run.fail(message);
    self
  }

  #[must_use]
  pub fn is_running(&self) -> bool {
    self.run.is_running()
  }

  #[must_use]
  pub fn failed(&self) -> bool {
    match &self.run {
      BashRun::Running => false,
      BashRun::Complete { exit_code, .. } | BashRun::Cancelled { exit_code, .. } => {
        exit_code.is_some_and(|code| code != 0)
      }
      BashRun::Failed { .. } => true,
    }
  }
}

#[must_use]
pub fn render_bash_execution(
  card: &BashExecutionCard,
  frame: usize,
  expanded: bool,
  cancel_hint: &str,
  theme: &Theme,
  width: usize,
) -> Vec<Line> {
  let key_style = if card.excluded {
    theme.fg_style(ThemeColor::Dim)
  } else {
    theme.fg_style(ThemeColor::BashMode)
  };
  let command_style = match &card.run {
    BashRun::Running if card.output.is_empty() => key_style,
    BashRun::Running
    | BashRun::Complete { .. }
    | BashRun::Cancelled { .. }
    | BashRun::Failed { .. } => theme.fg_style(ThemeColor::BashMode),
  };
  let muted = theme.fg_style(ThemeColor::Muted);
  let border = |width: usize| -> Line {
    vec![Span::styled(
      crate::render::glyphs::RULE.repeat(width.max(1)),
      key_style,
    )]
  };
  let content_width = width.saturating_sub(2).max(1);
  let mut rows: Vec<Line> = Vec::new();
  rows.push(border(width));
  for wrapped in wrap_text(&format!("$ {}", card.command), content_width) {
    let mut row: Line = vec![Span::raw(" ".to_string())];
    row.extend(
      wrapped
        .into_iter()
        .map(|span| Span::styled(span.content, command_style)),
    );
    rows.push(row);
  }
  let output = &card.output[tail_start(&card.output)..];
  let (context, _view_cut) = crate::input::bash_bang::truncate_tail(output);
  let logical: Vec<&str> = if context.is_empty() {
    Vec::new()
  } else {
    context.split('\n').collect()
  };
  let shown: &[&str] = if expanded || logical.len() <= PREVIEW_LINES {
    &logical
  } else {
    &logical[logical.len() - PREVIEW_LINES..]
  };
  let mut visual: Vec<Line> = Vec::new();
  for line in shown {
    if line.is_empty() {
      visual.push(Vec::new());
      continue;
    }
    for wrapped in wrap_text(line, content_width) {
      let mut row: Line = vec![Span::raw(" ".to_string())];
      row.extend(
        wrapped
          .into_iter()
          .map(|span| Span::styled(span.content, muted)),
      );
      visual.push(row);
    }
  }
  if !visual.is_empty() {
    visual.insert(0, Vec::new());
    if !expanded && visual.len() > PREVIEW_LINES {
      visual = visual.split_off(visual.len() - PREVIEW_LINES);
    }
    rows.extend(visual);
  }
  match &card.run {
    BashRun::Running => {
      rows.push(Vec::new());
      let spinner = crate::render::glyphs::SPINNER[frame % crate::render::glyphs::SPINNER.len()];
      rows.push(vec![
        Span::raw(" ".to_string()),
        Span::styled(spinner.to_string(), muted),
        Span::raw(" ".to_string()),
        Span::styled(format!("Running... ({cancel_hint} to cancel)"), muted),
      ]);
    }
    BashRun::Complete { .. } | BashRun::Cancelled { .. } | BashRun::Failed { .. } => {
      push_status_rows(&mut rows, &card.run, expanded, logical.len(), theme, muted);
    }
  }
  rows.push(border(width));
  rows
}

fn push_status_rows(
  rows: &mut Vec<Line>,
  run: &BashRun,
  expanded: bool,
  line_count: usize,
  theme: &Theme,
  muted: Style,
) {
  let (status, omitted, artifact): (
    Option<(String, Style)>,
    Option<&eukhe_types::output::OmittedOutput>,
    Option<&str>,
  ) = match run {
    BashRun::Running => (None, None, None),
    BashRun::Complete {
      exit_code,
      omitted,
      artifact,
    } => (
      exit_code
        .filter(|&code| code != 0)
        .map(|code| (format!("(exit {code})"), theme.fg_style(ThemeColor::Error))),
      omitted.as_ref(),
      artifact.as_deref(),
    ),
    BashRun::Cancelled {
      exit_code: _,
      omitted,
      artifact,
    } => (
      Some((
        "(cancelled)".to_string(),
        theme.fg_style(ThemeColor::Warning),
      )),
      omitted.as_ref(),
      artifact.as_deref(),
    ),
    BashRun::Failed { message } => (
      Some((
        format!("(failed: {message})"),
        theme.fg_style(ThemeColor::Error),
      )),
      None,
      None,
    ),
  };
  let mut parts: Vec<(String, Style)> = Vec::new();
  if !expanded {
    let hidden = line_count.saturating_sub(PREVIEW_LINES);
    if hidden > 0 {
      parts.push((format!("... {hidden} more lines"), muted));
    }
  }
  if let Some(status) = status {
    parts.push(status);
  }
  if omitted.is_some() || artifact.is_some() {
    parts.push((
      format!(
        "Output bounded. {}",
        eukhe_types::output::describe_bound(omitted, artifact)
      ),
      theme.fg_style(ThemeColor::Warning),
    ));
  }
  if !parts.is_empty() {
    rows.push(Vec::new());
    for (text, style) in parts {
      rows.push(vec![Span::raw(" ".to_string()), Span::styled(text, style)]);
    }
  }
}

#[test]
fn streamed_tail_matches_eager_trimming_through_compaction() {
  use crate::preferences::theme::ColorMode;
  let theme = Theme::builtin("forge", ColorMode::Color256);
  let mut card = BashExecutionCard::new_running("id", "cmd", false);
  let mut eager = card.clone();
  let large = "界".repeat(TAIL_WINDOW);
  let fill = "x".repeat(TAIL_SLACK - 1);
  for chunk in [
    large.as_str(),
    "\r",
    "\n\x1b[31mred\x1b[0m\r\n",
    fill.as_str(),
    "終\rnext",
    "\n",
  ] {
    card = card.append_output(chunk);
    eager
      .output
      .push_str(&strip_ansi(chunk).replace("\r\n", "\n").replace('\r', "\n"));
    let start = eager
      .output
      .floor_char_boundary(eager.output.len().saturating_sub(TAIL_MAX_BYTES + 1));
    eager.output.drain(..start);
    assert!(card.output.len() <= TAIL_WINDOW + TAIL_SLACK);
    assert_eq!(&card.output[tail_start(&card.output)..], eager.output);
    for expanded in [false, true] {
      let render = |card| render_bash_execution(card, 0, expanded, "Esc", &theme, 80);
      assert_eq!(render(&card), render(&eager));
    }
  }
  assert_eq!(card.clone().fail("failed").output, eager.output);
  assert_eq!(
    card.complete(Some(0), false, None, None).output,
    eager.output
  );
}
