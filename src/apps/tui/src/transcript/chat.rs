mod geometry;

use crate::preferences::theme::{Theme, ThemeBg, ThemeColor};
use crate::render::style::{Modifier, Style};
use crate::transcript::snapshot::RetryStartReason;
use crate::{Line, Span};

/// How much the transcript shows (TS `setChatDetail` levels).
///
/// The ladder is one thing at a time, and the default is the compact one:
/// thinking is a one-sentence summary row unless the level is `all`, the
/// explicit show-everything toggle (the expanded block was the
/// transcript's wall, operator 2026-12-09). An edit's diff renders whole
/// at every level -- the change is never behind an expansion.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Detail {
  /// `overview`: thinking collapsed, tool output collapsed.
  Overview,
  /// `details`: thinking collapsed, tool output collapsed (kept as the
  /// stored middle level; the output opens at `all`).
  Details,
  /// `all`: thinking expanded, tool output expanded.
  All,
}

impl Detail {
  /// The Ctrl+O cycle (TS `toggleToolOutputExpansion`): overview adds
  /// the output, details adds the expanded thinking, all wraps to
  /// overview.
  #[must_use]
  pub fn next(self) -> Self {
    match self {
      Detail::Overview => Detail::Details,
      Detail::Details => Detail::All,
      Detail::All => Detail::Overview,
    }
  }

  /// Tool output expands only at `all`: the level between the compact
  /// default and the show-everything toggle stays collapsed.
  #[must_use]
  pub fn tool_output_expanded(self) -> bool {
    matches!(self, Detail::All)
  }

  /// The stored wire name (TS `ChatDetail`): "overview" | "details" |
  /// "all".
  #[must_use]
  pub fn wire_name(self) -> &'static str {
    match self {
      Detail::Overview => "overview",
      Detail::Details => "details",
      Detail::All => "all",
    }
  }

  /// The level for a stored wire name (TS #2709 `getChatDetail`): an
  /// unset or unknown value reads as the `overview` startup level, the
  /// most collapsed one.
  #[must_use]
  pub fn from_wire_name(name: &str) -> Self {
    match name {
      "details" => Detail::Details,
      "all" => Detail::All,
      _ => Detail::Overview,
    }
  }
}

/// One rendered chat component.
#[derive(Debug, Clone, PartialEq)]
/// The style tier of a status row (TS `showStatus`/`showWarning`/`showError`).
pub enum StatusKind {
  /// Muted informational note.
  Info,
  /// Warning highlight.
  Warning,
  /// Error highlight.
  Error,
}

#[derive(Debug, Clone, PartialEq)]
pub enum ChatEntry {
  /// `showStatus` / `showWarning` / `showError` rows (startup notices,
  /// client notes, turn errors).
  Status { text: String, kind: StatusKind },
  /// The user's submitted prompt.
  User { text: String },
  /// A durable session-command echo row (`session_slash_command`):
  /// the command as typed, laid out like a user message.
  SlashCommand { text: String },
  /// The compaction summary row (TS `CompactionSummaryMessageComponent`):
  /// `* Context compacted` with the summary below.
  CompactionSummary {
    /// The summarizer's summary text.
    summary: String,
    /// The context size before the compaction (the expanded metadata).
    tokens_before: u64,
    /// `/compact <instructions>` focus guidance.
    custom_instructions: Option<String>,
  },
  /// One assistant message: ordered content blocks.
  Assistant(Box<AssistantMessage>),
  /// One tool call and its execution state (rendered by
  /// [`crate::tool_card`]).
  Tool(Box<ToolCallCard>),
  /// One agent-message summary row (TS `AgentMessageComponent`: the
  /// received transcript rows).
  AgentMessage(Box<crate::transcript::custom_message::AgentMessageRow>),
  /// One skill-invocation card (TS `SkillInvocationMessageComponent`):
  /// the expandable `<skill>`-block card a user message carrying a
  /// skill invocation parses into (the trailing arguments render as the
  /// user block that follows it).
  SkillInvocation(Box<crate::transcript::custom_message::SkillInvocationRow>),
  /// One injected prompt row (TS `InjectedPromptMessageComponent`).
  InjectedPrompt(Box<crate::transcript::custom_message::InjectedPromptRow>),
  /// One `!`/`!!` bash run (TS `BashExecutionComponent`): the bordered
  /// card the live `bash_start`/`bash_output`/`bash_end` events, the
  /// replayed `bashExecution` row, and the pending-while-streaming hold
  /// all render through.
  BashExecution(Box<crate::transcript::bash_card::BashExecutionCard>),
  /// One background-shell completion row (TS `ShellCompletionComponent`).
  ShellCompletion(Box<crate::transcript::custom_message::ShellCompletionRow>),
  /// One refinement outcome row (TS `RefinementOutcomeMessageComponent`).
  RefinementOutcome(Box<crate::transcript::custom_message::RefinementOutcomeRow>),
  /// One generic custom row (TS `CustomMessageComponent` box).
  CustomPanel(Box<crate::transcript::custom_message::CustomPanelRow>),
  /// The chat memory's view at session open (`OptChat` spec section 10's startup
  /// print; rendered by the `chat_view_block` module): one collapsed
  /// summary row, the full `<chat>` text when expanded.
  ChatView(Box<eukhe_types::daemon::ChatViewSnapshot>),
  /// One agent-family row (rendered by the `swarm_block` module): an
  /// `@name` message the user sent to another agent, that agent's
  /// reply, or the `/agents` roster. Display only.
  Swarm(Box<crate::agents::swarm_block::SwarmRow>),
  /// The usage footer a turn that used tokens ends with (rendered by
  /// [`crate::turn_usage`]).
  TurnFooter(Box<crate::status::turn_usage::TurnUsage>),
}

// The card types live in `tool_card`; re-exported here because the
// transcript vocabulary (`ChatEntry`) is this module's.
pub use crate::transcript::tool_card::{render_tool_card, ToolCallCard, ToolResultView};
// The compaction rows (loader + summary) live in `compaction_row`; same
// re-export rule as the tool cards.
pub use crate::transcript::compaction_row::{
  render_compaction_loader, render_compaction_summary, CompactionReason, CompactionState,
};

/// An assistant message's visible content (tool calls move to cards).
#[derive(Debug, Clone, PartialEq)]
pub struct AssistantMessage {
  pub blocks: Vec<MessageBlock>,
  /// `toolUse` when the message carried tool calls (a message without
  /// them is the turn's reply).
  pub has_tool_calls: bool,
  /// The message is still streaming (an update may replace its blocks).
  pub streaming: bool,
  /// A failed assistant message's error row (TS renders abort and error
  /// text inside the message component): `aborted` always renders,
  /// `error` only without tool calls (their cards carry the failure).
  pub error: Option<String>,
  /// `stopReason: "aborted"`.
  pub aborted: bool,
}

/// The last text block of an assistant message's blocks.
pub(crate) fn last_text_block(blocks: &[MessageBlock]) -> Option<&str> {
  blocks.iter().rev().find_map(|block| match block {
    MessageBlock::Text(text) => Some(text.as_str()),
    MessageBlock::Thinking(_) => None,
  })
}

/// The last text block of the newest assistant entry in `chat`.
pub(crate) fn last_assistant_text(chat: &[ChatEntry]) -> Option<String> {
  chat.iter().rev().find_map(|entry| {
    if let ChatEntry::Assistant(message) = entry {
      last_text_block(&message.blocks).map(str::to_string)
    } else {
      None
    }
  })
}

impl AssistantMessage {
  /// A retry that failed after streaming replaces the error, not the
  /// reply's blocks: drop the error and say whether it changed.
  pub(crate) fn drop_error_after_streaming(&mut self) -> bool {
    if self.error.is_some() && !self.aborted && !self.blocks.is_empty() {
      self.error = None;
      return true;
    }
    false
  }

  /// The message contributes rows: a non-blank block (thinking renders
  /// at every detail level) or an error row.
  #[must_use]
  pub fn renders_rows(&self) -> bool {
    !geometry::visible_blocks(self).is_empty() || self.error.is_some()
  }
}

#[derive(Debug, Clone, PartialEq)]
pub enum MessageBlock {
  Thinking(String),
  Text(String),
}

/// The working loader (TS `Loader`): spinner + the turn phase's label, or a
/// tool-owned working message while one is set (TS `workingMessage`).
#[derive(Debug, Clone, PartialEq)]
pub struct WorkingState {
  /// Where the turn is ([`crate::activity::TurnPhase`] owns the label).
  pub phase: crate::status::activity::TurnPhase,
  /// A transient message owned by the running tool (TS
  /// `workingMessage`, set by the python-kernel bootstrap): replaces the
  /// activity label and the token count until the tool clears it.
  pub message: Option<String>,
  /// Streaming direction: `true` while tokens flow down.
  pub download: bool,
  pub tokens: u64,
  /// Whole seconds since the loader started.
  pub elapsed_secs: u64,
}

/// TS `message_end`'s aborted arm: the live abort row's text -- the retry
/// count and the working-elapsed suffix ride the client, never the wire
/// (the rebuild path keeps the stored "Operation aborted").
#[must_use]
pub fn live_abort_text(retry_attempt: u32, elapsed_secs: Option<u64>) -> String {
  let elapsed_suffix = elapsed_secs.map_or_default(|secs| {
    format!(
      "{}{}",
      crate::render::glyphs::SEP,
      format_working_elapsed(secs)
    )
  });
  if retry_attempt > 0 {
    format!(
      "Aborted after {retry_attempt} retry attempt{}{elapsed_suffix}",
      if retry_attempt > 1 { "s" } else { "" }
    )
  } else {
    format!("Operation aborted{elapsed_suffix}")
  }
}

/// TS `formatWorkingElapsed`: "3s", "1m 05s", "1h 02m 03s", "1d 02h 03m 04s".
#[must_use]
pub fn format_working_elapsed(total_secs: u64) -> String {
  let secs = total_secs % 60;
  let total_mins = total_secs / 60;
  let mins = total_mins % 60;
  let hours = total_mins / 60;
  if total_mins == 0 {
    return format!("{secs}s");
  }
  if hours == 0 {
    return format!("{mins}m {secs:02}s");
  }
  let days = hours / 24;
  if days == 0 {
    return format!("{hours}h {mins:02}m {secs:02}s");
  }
  format!("{days}d {:02}h {mins:02}m {secs:02}s", hours % 24)
}

impl WorkingState {
  #[must_use]
  pub fn label(&self) -> String {
    // A tool-provided working message owns the loader line: plain
    // "<message> <elapsed>" (TS `getWorkingLoaderMessage`).
    if let Some(message) = &self.message {
      return format!("{message} {}", format_working_elapsed(self.elapsed_secs));
    }
    let mut parts = vec![self.phase.label().to_string()];
    parts.push(format_working_elapsed(self.elapsed_secs));
    if self.tokens > 0 {
      parts.push(format!(
        "{} {} tokens",
        if self.download {
          crate::render::glyphs::DOWN
        } else {
          crate::render::glyphs::UP
        },
        crate::status::chrome::format_token_count(self.tokens)
      ));
    }
    parts.join(crate::render::glyphs::SEP)
  }
}

/// The working pulse icon at `frame` ([`crate::glyphs::WORKING`], TS
/// `theme/working-icon.ts`): the shared "still working" marker across
/// the agents view, the subagent tray, and in-progress tool markers.
#[must_use]
pub fn working_icon_frame(frame: usize) -> &'static str {
  crate::render::glyphs::WORKING[frame % crate::render::glyphs::WORKING.len()]
}

/// A blank line (`Spacer(1)`).
fn spacer() -> Line {
  Vec::new()
}

/// Pad a rendered line to the full width with a base style.
pub(crate) fn pad_to(line: Line, width: usize, base: Style) -> Line {
  let used = crate::render::width::line_width(&line);
  let mut out = line;
  if used < width {
    out.push(Span::styled(" ".repeat(width - used), base));
  }
  out
}

/// Render a status text (TS `Text` with paddingX=1, paddingY=0): wrapped at
/// `width - 2`, one leading margin column, padded to the full width.
#[must_use]
pub fn render_text_rows(text: &str, style: Style, width: usize) -> Vec<Line> {
  if text.trim().is_empty() {
    return Vec::new();
  }
  let content_width = width.saturating_sub(2).max(1);
  let wrapped = crate::render::width::wrap_text(text, content_width);
  let row_count = wrapped.len();
  let mut out = Vec::new();
  for (index, line) in wrapped.into_iter().enumerate() {
    let mut row: Line = vec![Span::raw(" ")];
    row.extend(
      line
        .into_iter()
        .map(|span| Span::styled(span.content, style)),
    );
    let padding_style = if index + 1 < row_count {
      style
    } else {
      Style::default()
    };
    out.push(pad_to(row, width, padding_style));
  }
  out
}

/// The user-message block (TS `UserMessageComponent` on `userMessageBg`
/// without its blank top and bottom rows, the tight layout): the accent
/// `>` mark in the user gutter, markdown inside colored
/// `userMessageText`, the whole row on the band. The
/// prompt-highlight tokens (the accent command segment of a recognized
/// leading slash command, the `@path`/`--flag` argument tokens) render in
/// their own colors: TS masks them to same-width placeholders before the
/// markdown layout and restores them after, so markdown cannot wrap,
/// emphasize, or eat them (`HighlightedMarkdown` + `PromptTokenMask`).
#[must_use]
pub fn render_user_block(
  text: &str,
  theme: &Theme,
  code_block_indent: &str,
  width: usize,
) -> Vec<Line> {
  let gutter = crate::render::rows::Gutter::User;
  let bg = theme.bg_style(ThemeBg::UserMessageBg);
  let content_width = gutter.body_width(width);
  let body = theme.fg_style(ThemeColor::UserMessageText);
  let mark = Span::styled(
    crate::render::glyphs::MARK_USER,
    bg.patch(theme.fg_style(ThemeColor::Accent)),
  );
  let mut md = crate::render::markdown::MarkdownStyle::from_theme(theme);
  md.code_block_indent = code_block_indent.to_string();
  let tokens = geometry::user_mask(text);
  let mut rendered = crate::render::markdown::render_markdown(&tokens.text, content_width, &md);
  if rendered.is_empty() {
    rendered.push(Vec::new());
  }
  let mut mark = Some(mark);
  let mut rows: Vec<Line> = Vec::new();
  for line in rendered {
    // The gutter's spaces sit on the band too.
    let mut row: Line = gutter
      .lead(mark.take(), theme)
      .into_iter()
      .map(|span| Span::styled(span.content, bg.patch(span.style)))
      .collect();
    let restyled: Line = line
      .into_iter()
      .map(|span| {
        let mut style = bg.patch(body);
        if span.style.add_modifier.contains(Modifier::UNDERLINED) {
          style = style.add_modifier(Modifier::UNDERLINED);
        }
        if span.style.fg == md.link_url.fg {
          style = style.patch(md.link_url);
        }
        Span::styled(span.content, style)
      })
      .collect();
    row.extend(tokens.restore_line(theme, &restyled));
    rows.push(pad_to(row, width, bg));
  }
  // Zone markers: `A` on the first block row, `B`/`C` on the last (TS
  // `UserMessageComponent.render`).
  crate::terminal::osc133::mark_message(&mut rows);
  rows
}

fn thinking_meta_text(duration_ms: Option<u64>, tokens: u64) -> String {
  duration_ms.map_or_else(
    || format!("thinking · ~{tokens} tok"),
    |ms| format!("thinking · {:.1}s · ~{tokens} tok", ms as f64 / 1000.0),
  )
}

/// Thinking body lines shown before a folded `details` preview.
pub(crate) const THINKING_PREVIEW_LINES: usize = 3;

/// One assistant message: one blank row before it when it renders
/// anything (it opens a step or the reply), then its visible blocks with
/// no blank row between them (text as markdown at the agent text column,
/// `mdBody` for the answer and `muted` for step commentary, thinking as
/// its one dim summary row, or expanded under a
/// `- thinking` header behind the dim bar) except the one blank row
/// before a settled reply's text when thinking leads it, then its error
/// row set off by one blank row.
pub fn render_assistant(
  message: &AssistantMessage,
  detail: Detail,
  theme: &Theme,
  code_block_indent: &str,
  width: usize,
  cache: &mut crate::render::markdown::MarkdownBlockCache,
) -> Vec<Line> {
  render_assistant_blocks(
    message,
    detail,
    theme,
    code_block_indent,
    width,
    cache,
    AssistantThinking {
      expanded: &|_| false,
      meta: &|_| None,
    },
  )
}

/// Per-block thinking expansion and timing for one assistant message.
#[derive(Clone, Copy)]
pub struct AssistantThinking<'a> {
  pub expanded: &'a dyn Fn(usize) -> bool,
  pub meta: &'a dyn Fn(usize) -> Option<(Option<u64>, u64)>,
}

/// One assistant message with per-block thinking expansion and timing.
pub fn render_assistant_blocks(
  message: &AssistantMessage,
  detail: Detail,
  theme: &Theme,
  code_block_indent: &str,
  width: usize,
  cache: &mut crate::render::markdown::MarkdownBlockCache,
  thinking: AssistantThinking<'_>,
) -> Vec<Line> {
  let visible_blocks = geometry::visible_blocks(message);
  let has_visible_content = !visible_blocks.is_empty();
  // The reply seam: the visible block index of a settled reply's text
  // when another block (its thinking) leads it.
  let reply_seam = if message.has_tool_calls || message.streaming {
    None
  } else {
    visible_blocks
      .iter()
      .rposition(|block| matches!(block, MessageBlock::Text(_)))
      .filter(|index| *index > 0)
  };
  let mut out: Vec<Line> = Vec::new();
  if has_visible_content || message.error.is_some() {
    out.push(spacer());
  }
  let mut md = crate::render::markdown::MarkdownStyle::from_theme(theme);
  md.code_block_indent = code_block_indent.to_string();
  // Step commentary (the text of a message with tool calls) reads in the
  // secondary tier; the answer keeps the body colour.
  let text_tag = if message.has_tool_calls {
    md.body = theme.fg_style(ThemeColor::Muted);
    geometry::COMMENTARY_CACHE_TAG
  } else {
    ""
  };
  for (index, block) in visible_blocks.iter().enumerate() {
    if reply_seam == Some(index) {
      out.push(spacer());
    }
    match block {
      MessageBlock::Text(text) => {
        let rows = render_text_block(text, &md, text_tag, theme, width, cache);
        out.extend(fold_rows(
          rows,
          message.has_tool_calls,
          detail,
          theme,
          width,
          crate::render::rows::Gutter::Text.body_col(),
        ));
      }
      MessageBlock::Thinking(text)
        if detail == Detail::All
          || (detail == Detail::Details && message.streaming)
          || (thinking.expanded)(index) =>
      {
        let mut rows = render_thinking_block(text, theme, &md, width, cache);
        if let Some((duration_ms, tokens)) = (thinking.meta)(index) {
          let label = thinking_meta_text(duration_ms, tokens);
          rows.insert(
            1,
            pad_to(
              vec![Span::styled(label, theme.fg_style(ThemeColor::Dim))],
              width,
              Style::default(),
            ),
          );
        }
        out.extend(rows);
      }
      MessageBlock::Thinking(text) if detail == Detail::Details => {
        let mut rows = render_thinking_block(text, theme, &md, width, cache);
        let budget = 1 + THINKING_PREVIEW_LINES;
        if rows.len() > budget {
          let hidden = rows.len() - budget;
          rows.truncate(budget);
          let dim = theme.fg_style(ThemeColor::Dim);
          let (duration_ms, tokens) = (thinking.meta)(index)
            .unwrap_or_else(|| (None, (text.chars().count() / 4).max(1) as u64));
          let time =
            duration_ms.map_or(String::new(), |ms| format!(" · {:.1}s", ms as f64 / 1000.0));
          rows.push(pad_to(
            vec![
              Span::raw("   ".to_owned()),
              Span::styled(crate::render::glyphs::QUOTE_BAR, dim),
              Span::styled(
                format!(
                  "{} +{hidden} lines{time} · ~{tokens} tok (Ctrl+T toggle, Ctrl+O all)",
                  crate::render::glyphs::ELLIPSIS
                ),
                dim,
              ),
            ],
            width,
            Style::default(),
          ));
        }
        out.extend(rows);
      }
      MessageBlock::Thinking(text) => {
        let summary = crate::render::rows::thinking_summary(text, width);
        let style = theme.fg_style(ThemeColor::ThinkingText);
        out.push(pad_to(
          vec![Span::styled(summary, style)],
          width,
          Style::default(),
        ));
      }
    }
  }
  if let Some(error) = &message.error {
    if has_visible_content {
      out.push(spacer());
    }
    let merged = crate::transcript::error_summary::format_inline_login_recovery_message(error);
    out.extend(step_marked(
      crate::transcript::error_summary::render_collapsible_error(
        merged.as_deref().unwrap_or(error),
        None,
        detail.tool_output_expanded(),
        ThemeColor::Error,
        theme,
        step_marked_width(width),
      ),
      Span::styled(
        crate::render::glyphs::FAIL,
        theme.fg_style(ThemeColor::Error),
      ),
      width,
    ));
    if !message.aborted {
      if let Some(report) = crate::transcript::error_summary::failure_report(error, None) {
        out.extend(step_marked(
          crate::transcript::error_summary::render_collapsible_error(
            &report,
            None,
            true,
            ThemeColor::Warning,
            theme,
            step_marked_width(width),
          ),
          Span::styled(
            crate::render::glyphs::WARN,
            theme.fg_style(ThemeColor::Warning),
          ),
          width,
        ));
      }
    }
  }
  if !message.has_tool_calls {
    crate::terminal::osc133::mark_message(&mut out);
  }
  out
}

/// The width a one-cell-marked step row's body renders at: the step
/// gutter's body column less the one space the error rows lead with.
fn step_marked_width(width: usize) -> usize {
  width.saturating_sub(crate::render::rows::Gutter::Step.body_col() - 1)
}

/// Rows rendered at [`step_marked_width`] (each leading with one space)
/// moved into the step gutter: `mark` at the mark column of the first,
/// the body at the step body column on every row.
fn step_marked(rows: Vec<Line>, mark: Span, width: usize) -> Vec<Line> {
  let gutter = crate::render::rows::Gutter::Step;
  let mut mark = Some(mark);
  rows
    .into_iter()
    .map(|line| {
      let mut row = if let Some(mark) = mark.take() {
        vec![Span::raw(" ".repeat(gutter.mark_col())), mark]
      } else {
        vec![Span::raw(" ".repeat(gutter.body_col() - 1))]
      };
      row.extend(line);
      pad_to(row, width, Style::default())
    })
    .collect()
}

/// The head rows a foldable block shows before its fold.
pub(crate) const FOLD_HEAD: usize = 8;

/// A foldable block (a mid-turn commentary block of a message with tool
/// calls, a long `Info` status row) folds to its head with a count of
/// the hidden rows at column `indent`, unless the chat is at
/// `Detail::All`; a block that never folds (the answer of a turn, a
/// warning, an error) shows in full.
pub(crate) fn fold_rows(
  mut rows: Vec<Line>,
  foldable: bool,
  detail: Detail,
  theme: &Theme,
  width: usize,
  indent: usize,
) -> Vec<Line> {
  if !foldable || detail.tool_output_expanded() || rows.len() <= FOLD_HEAD + 1 {
    return rows;
  }
  let hidden = rows.len() - FOLD_HEAD;
  rows.truncate(FOLD_HEAD);
  let tail = vec![
    Span::raw(" ".repeat(indent)),
    Span::styled(
      format!(
        "{} +{hidden} lines (Ctrl+O shows all)",
        crate::render::glyphs::ELLIPSIS
      ),
      theme.fg_style(ThemeColor::Dim),
    ),
  ];
  rows.push(pad_to(tail, width, Style::default()));
  rows
}

/// Markdown rows with TS margins: rendered at `width - 2`, one leading margin
/// column, padded to the full width.
pub(crate) fn render_markdown_block(
  text: &str,
  md: &crate::render::markdown::MarkdownStyle,
  width: usize,
  cache: &mut crate::render::markdown::MarkdownBlockCache,
) -> Vec<Line> {
  let content_width = width.saturating_sub(2).max(1);
  let rendered =
    crate::render::markdown::render_markdown_tagged(text.trim(), content_width, md, "", cache);
  let mut out = Vec::new();
  for line in rendered {
    let mut row: Line = vec![Span::styled(" ".to_string(), Style::default())];
    row.extend(line);
    out.push(pad_to(row, width, Style::default()));
  }
  out
}

/// Agent text: markdown wrapped at the agent text column's width, each
/// row in the gutter's text column. Padding never carries the content
/// style (see `render_markdown_block`).
fn render_text_block(
  text: &str,
  md: &crate::render::markdown::MarkdownStyle,
  style_tag: &str,
  theme: &Theme,
  width: usize,
  cache: &mut crate::render::markdown::MarkdownBlockCache,
) -> Vec<Line> {
  let gutter = crate::render::rows::Gutter::Text;
  let rendered = crate::render::markdown::render_markdown_tagged(
    text.trim(),
    gutter.body_width(width),
    md,
    style_tag,
    cache,
  );
  gutter.place(None, rendered, theme, width)
}

/// The expanded thinking block (`all`): a dim `- thinking` header in the
/// step column, then markdown with every style collapsed to the thinking
/// style (`thinkingText`, italic) behind the dim bar, dense -- the blank
/// rows markdown puts between its blocks are dropped, so each paragraph
/// starts on the row after the previous one. Live and settled alike: the
/// level that shows everything shows the whole block.
fn render_thinking_block(
  text: &str,
  theme: &Theme,
  md: &crate::render::markdown::MarkdownStyle,
  width: usize,
  cache: &mut crate::render::markdown::MarkdownBlockCache,
) -> Vec<Line> {
  let dim = theme.fg_style(ThemeColor::Dim);
  let md = geometry::thinking_style(md, theme);
  let quote = crate::render::rows::Gutter::StepQuote;
  let rendered = crate::render::markdown::render_markdown_tagged(
    text.trim(),
    quote.body_width(width),
    &md,
    geometry::THINKING_CACHE_TAG,
    cache,
  );
  let body: Vec<Line> = rendered
    .into_iter()
    .filter(|line| !geometry::is_blank_row(line))
    .collect();
  let mut header = crate::render::rows::Gutter::Step.lead(
    Some(Span::styled(
      crate::render::glyphs::MARK_THINKING_EXPANDED,
      dim,
    )),
    theme,
  );
  header.push(Span::styled(crate::render::rows::THINKING_LABEL, dim));
  let mut out = vec![pad_to(header, width, Style::default())];
  out.extend(quote.place(None, body, theme, width));
  out
}

/// The working loader rows (TS `Loader.render`: `["", spinner + message]`).
#[must_use]
pub fn render_loader(
  working: &WorkingState,
  frame: usize,
  theme: &Theme,
  width: usize,
) -> Vec<Line> {
  let accent = theme.fg_style(ThemeColor::Accent);
  let muted = theme.fg_style(ThemeColor::Muted);
  let spinner = crate::render::glyphs::SPINNER[frame % crate::render::glyphs::SPINNER.len()];
  let message = working.label();
  let mut row: Line = vec![Span::styled(" ".to_string(), Style::default())];
  row.push(Span::styled(spinner.to_string(), accent));
  if !message.is_empty() {
    row.push(Span::raw(" ".to_string()));
    row.push(Span::styled(message, muted));
  }
  vec![spacer(), pad_to(row, width, Style::default())]
}

/// An in-flight provider auto-retry (TS `retryLoader` + `CountdownTimer`):
/// replaces the working loader until the retry loop settles.
#[derive(Debug, Clone, PartialEq)]
pub struct RetryState {
  pub attempt: u32,
  /// Absent when the session did not report its retry policy.
  pub max_attempts: Option<u32>,
  pub ends_at: std::time::Instant,
  /// The provider error that started this retry (TS `errorMessage`).
  pub error_message: String,
  /// Why the retry started: a quick retry counts down; a provider
  /// failover switch names the backup the turn re-routes to.
  pub reason: RetryStartReason,
}

impl RetryState {
  /// Whole seconds left in the countdown (never negative).
  #[must_use]
  pub fn seconds_left(&self) -> u64 {
    self
      .ends_at
      .saturating_duration_since(std::time::Instant::now())
      .as_secs()
  }

  /// The loader message for this retry. (SANCTIONED DIVERGENCE from the
  /// TS `auto_retry_start` rendering, operator ruling 2026-09-23: the
  /// quick-retry line names the ERROR too, not just the attempt -- this
  /// one transient line is the only error the chat shows while the
  /// episode runs, updated in place with the retry count and the
  /// time-until-next-retry countdown.)
  fn message(&self) -> String {
    match &self.reason {
      RetryStartReason::Quick => {
        let attempts = if let Some(max_attempts) = self.max_attempts {
          format!("{}/{max_attempts}", self.attempt)
        } else {
          self.attempt.to_string()
        };
        format!(
          "{} -- retrying ({attempts}) in {}s...",
          self.error_message,
          self.seconds_left()
        )
      }
      RetryStartReason::Backup { backup_model } => {
        format!("Trying {backup_model} -- {}", self.error_message)
      }
    }
  }
}

/// The retry loader rows (TS `auto_retry_start` rendering: muted spinner +
/// the retry message), led by the turn's elapsed time: the retry is a
/// phase of the turn, and its clock stays on screen (ahead of the
/// message, which a long provider error can run past the row's end).
#[must_use]
pub fn render_retry(
  retry: &RetryState,
  turn_elapsed_secs: u64,
  frame: usize,
  theme: &Theme,
  width: usize,
) -> Vec<Line> {
  let muted = theme.fg_style(ThemeColor::Muted);
  let spinner = crate::render::glyphs::SPINNER[frame % crate::render::glyphs::SPINNER.len()];
  let message = format!(
    "{}{}{}",
    format_working_elapsed(turn_elapsed_secs),
    crate::render::glyphs::SEP,
    retry.message()
  );
  let mut row: Line = vec![Span::styled(" ".to_string(), Style::default())];
  row.push(Span::styled(spinner.to_string(), muted));
  // The gap between the spinner and the label is unstyled (the TS
  // `Loader` pen reset -- see `render_loader`).
  row.push(Span::raw(" ".to_string()));
  row.push(Span::styled(message, muted));
  vec![spacer(), pad_to(row, width, Style::default())]
}
