use crate::error_summary::strip_ansi;
use crate::style::Style;
use crate::theme::{Theme, ThemeColor};
use crate::width::wrap_text;
use crate::{Line, Span};

const PREVIEW_LINES: usize = 20;

/// One user-bash run's lifecycle.
#[derive(Debug, Clone, PartialEq)]
pub enum BashRun {
  /// The run is still going (the loader owns the status row).
  Running,
  /// The run settled (TS `setComplete`); a non-zero exit marks it failed.
  Complete {
    exit_code: Option<i64>,
    /// What the daemon's one bound left out of the run's output.
    omitted: Option<eukhe_types::output::OmittedOutput>,
    /// Where the daemon stored the complete output.
    artifact: Option<String>,
  },
  /// The run was cancelled (TS `setComplete` with `cancelled`).
  Cancelled {
    exit_code: Option<i64>,
    omitted: Option<eukhe_types::output::OmittedOutput>,
    artifact: Option<String>,
  },
  /// The run failed before producing a result (TS `setFailed`, e.g. a
  /// spawn failure).
  Failed { message: String },
}

impl BashRun {
  /// The terminal transition `complete` applies to a running run; a
  /// non-running run keeps its state.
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

  /// The terminal transition `fail` applies to a running run; a
  /// non-running run keeps its state.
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

  /// Whether the run is still going.
  #[must_use]
  pub fn is_running(&self) -> bool {
    match self {
      Self::Running => true,
      Self::Complete { .. } | Self::Cancelled { .. } | Self::Failed { .. } => false,
    }
  }
}

/// One user-bash run card. `output` mirrors the TS component's
/// accumulation (chunks merge into the open line), kept to the tail the
/// renderer needs.
#[derive(Debug, Clone, PartialEq)]
pub struct BashExecutionCard {
  pub id: String,
  pub command: String,
  pub excluded: bool,
  pub output: String,
  pub run: BashRun,
  /// The mounted row skips its leading spacer against an agent-message
  /// row (TS `suppressLeadingSpace`).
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

  /// Consuming transition: one streamed chunk (TS `appendOutput`). Strip
  /// ANSI, normalize carriage returns, merge into the accumulated output
  /// (the first new line continues the last open line), then keep only
  /// the tail `truncate_tail` needs.
  #[must_use]
  pub fn append_output(mut self, chunk: &str) -> Self {
    let clean = strip_ansi(chunk).replace("\r\n", "\n").replace('\r', "\n");
    self.output.push_str(&clean);
    let keep_from = self.output.floor_char_boundary(
      self
        .output
        .len()
        .saturating_sub(crate::bash_bang::TAIL_MAX_BYTES + 1),
    );
    self.output.drain(..keep_from);
    self
  }

  /// Consuming transition: the run settled (TS `setComplete`): cancelled
  /// outranks the exit code; a non-zero exit marks the run failed. Only
  /// a running run transitions.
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

  /// Consuming transition: the run failed before producing a result (TS
  /// `setFailed`, e.g. a spawn failure). Only a running run transitions.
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
      crate::glyphs::RULE.repeat(width.max(1)),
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
  let (context, _view_cut) = crate::bash_bang::truncate_tail(&card.output);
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
      // The loader (TS `Loader`: a blank row, then the spinner and the
      // message, both muted around an unstyled gap).
      rows.push(Vec::new());
      let spinner = crate::glyphs::SPINNER[frame % crate::glyphs::SPINNER.len()];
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
  // The status rows (TS `statusParts`, each on its own padded row
  // after a leading blank).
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

#[cfg(test)]
#[path = "bash_card_tests.rs"]
mod tests;
