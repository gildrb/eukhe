use crate::error_summary::strip_ansi;
use crate::theme::{Theme, ThemeColor};
use crate::width::wrap_text;
use crate::{Line, Span};

/// The preview's visual-line budget (TS `PREVIEW_LINES`).
const PREVIEW_LINES: usize = 20;

/// One user-bash run card. `output` mirrors the TS component's
/// accumulation (chunks merge into the open line), kept to the tail the
/// renderer needs.
#[derive(Debug, Clone, PartialEq)]
pub struct BashExecutionCard {
  /// The live card's transcript identity (durable rows render
  /// id-lessly like other settled entries).
  pub id: String,
  pub command: String,
  /// The `!!` variant: the border and header render dim instead of the
  /// bash-mode color (TS `excludeFromContext` picks the color key).
  pub excluded: bool,
  /// The accumulated output (ANSI-stripped, newlines normalized), kept
  /// to its last `TAIL_MAX_BYTES + 1` bytes -- all `truncate_tail` needs
  /// for the same window and truncation flag.
  pub output: String,
  /// Whether the run is still going (the loader owns the status row).
  pub running: bool,
  pub exit_code: Option<i64>,
  pub cancelled: bool,
  pub error_message: Option<String>,
  /// What the daemon's one bound left out of the run's output.
  pub omitted: Option<eukhe_types::output::OmittedOutput>,
  /// Where the daemon stored the complete output.
  pub artifact: Option<String>,
  /// The mounted row skips its leading spacer against an agent-message
  /// row (TS `suppressLeadingSpace`).
  pub suppress_leading_space: bool,
}

impl BashExecutionCard {
  /// A running card for one dispatched command (TS the constructor's
  /// `Running...` loader state).
  #[must_use]
  pub fn new_running(id: &str, command: &str, excluded: bool) -> Self {
    Self {
      id: id.to_string(),
      command: command.to_string(),
      excluded,
      output: String::new(),
      running: true,
      exit_code: None,
      cancelled: false,
      error_message: None,
      omitted: None,
      artifact: None,
      suppress_leading_space: false,
    }
  }

  /// A settled card for a replayed durable `bashExecution` row (TS
  /// `addMessageToChat` constructs the component, appends the recorded
  /// output, and completes it).
  #[must_use]
  pub fn settled(command: &str, excluded: bool) -> Self {
    let mut card = Self::new_running("", command, excluded);
    card.running = false;
    card
  }

  /// One streamed chunk (TS `appendOutput`): strip ANSI, normalize
  /// carriage returns, merge into the accumulated output (the first
  /// new line continues the last open line), then keep only the tail
  /// `truncate_tail` needs.
  pub fn append_output(&mut self, chunk: &str) {
    let clean = strip_ansi(chunk).replace("\r\n", "\n").replace('\r', "\n");
    self.output.push_str(&clean);
    let keep_from = self.output.floor_char_boundary(
      self
        .output
        .len()
        .saturating_sub(crate::bash_bang::TAIL_MAX_BYTES + 1),
    );
    self.output.drain(..keep_from);
  }

  /// The run settled (TS `setComplete`): cancelled outranks the exit
  /// code; a non-zero exit marks the run failed.
  pub fn set_complete(
    &mut self,
    exit_code: Option<i64>,
    cancelled: bool,
    omitted: Option<eukhe_types::output::OmittedOutput>,
    artifact: Option<String>,
  ) {
    self.running = false;
    self.exit_code = exit_code;
    self.cancelled = cancelled;
    self.omitted = omitted;
    self.artifact = artifact;
  }

  /// The run failed before producing a result (TS `setFailed`, e.g. a
  /// spawn failure).
  pub fn set_failed(&mut self, message: &str) {
    self.running = false;
    self.error_message = Some(message.to_string());
  }

  /// Whether the status row shows a failure marker (TS `setComplete`
  /// classifies `exit !== 0` as the error status).
  #[must_use]
  pub fn failed(&self) -> bool {
    self.error_message.is_some() || self.exit_code.is_some_and(|code| code != 0)
  }
}

/// The card's rows (TS the component's render): the full-width borders,
/// the `$ command` header, the output preview, and the loader or status
/// rows. The leading spacer lives with the caller (the chat entry
/// spacing owns it).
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
  let command_style = if card.running && card.output.is_empty() {
    key_style
  } else {
    theme.fg_style(ThemeColor::BashMode)
  };
  let muted = theme.fg_style(ThemeColor::Muted);
  let border = |width: usize| -> Line {
    vec![Span::styled(
      crate::glyphs::RULE.repeat(width.max(1)),
      key_style,
    )]
  };
  // TS `Text(..., 1, 0)`: content wraps two columns inside the box.
  let content_width = width.saturating_sub(2).max(1);
  let mut rows: Vec<Line> = Vec::new();
  rows.push(border(width));
  // The `$ command` header (TS styles the text, the leading space is
  // the Text padding and stays uncolored).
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
    // TS styles the block with a leading `\n` (`new Text("\n...")`),
    // so the block opens with a blank row.
    visual.insert(0, Vec::new());
    if !expanded && visual.len() > PREVIEW_LINES {
      visual = visual.split_off(visual.len() - PREVIEW_LINES);
    }
    rows.extend(visual);
  }
  if card.running {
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
  } else {
    // The status rows (TS `statusParts`, each on its own padded row
    // after a leading blank).
    let mut parts: Vec<(String, crate::style::Style)> = Vec::new();
    if !expanded {
      let hidden = logical.len().saturating_sub(PREVIEW_LINES);
      if hidden > 0 {
        parts.push((format!("... {hidden} more lines"), muted));
      }
    }
    if card.cancelled {
      parts.push((
        "(cancelled)".to_string(),
        theme.fg_style(ThemeColor::Warning),
      ));
    } else if card.failed() {
      let text = if let Some(message) = &card.error_message {
        format!("(failed: {message})")
      } else {
        format!("(exit {})", card.exit_code.unwrap_or_default())
      };
      parts.push((text, theme.fg_style(ThemeColor::Error)));
    }
    if card.omitted.is_some() || card.artifact.is_some() {
      parts.push((
        format!(
          "Output bounded. {}",
          eukhe_types::output::describe_bound(card.omitted.as_ref(), card.artifact.as_deref())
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
  rows.push(border(width));
  rows
}

#[cfg(test)]
#[path = "bash_card_tests.rs"]
mod tests;
