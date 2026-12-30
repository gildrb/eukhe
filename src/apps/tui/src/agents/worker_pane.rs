use eukhe_types::daemon::{StreamUpdate, WorkerRunState};

use crate::preferences::theme::{Theme, ThemeColor};
use crate::render::style::Modifier;
use crate::render::view::AgentView;
use crate::render::width::{pad_line, truncate_line};
use crate::status::activity::TurnPhase;
use crate::transcript::chat::{ChatEntry, ToolResultView, WorkingState};
use crate::transcript::snapshot::{attach_data_from_response, reconstruct, TurnUpdate};
use crate::{Line, Span};

pub const SPLIT_MIN_WIDTH: usize = 140;

pub const STRIP_ROWS: usize = 12;

const ATTACH_BUFFER_MAX: usize = 4096;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PaneMode {
  Hidden,
  Docked,
  Full,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Placement {
  None,
  Right { width: usize },
  Bottom { rows: usize },
  Full,
}

#[must_use]
pub fn placement(mode: PaneMode, width: usize, rows: usize, split: bool) -> Placement {
  match mode {
    PaneMode::Hidden => Placement::None,
    PaneMode::Full => Placement::Full,
    PaneMode::Docked if split && width >= SPLIT_MIN_WIDTH => Placement::Right {
      width: width * 2 / 5,
    },
    PaneMode::Docked => Placement::Bottom {
      rows: STRIP_ROWS.min(rows / 2),
    },
  }
}

#[derive(Debug)]
enum Attach {
  Pending(Vec<(u64, TurnUpdate)>),
  Live { sequence: u64 },
  Failed(String),
}

pub struct WorkerPane {
  pub active_session_id: String,
  pub name: String,
  pub state: WorkerRunState,
  pub mode: PaneMode,
  attach: Attach,
  view: Box<AgentView>,
  streaming_index: Option<usize>,
  adopted_index: Option<usize>,
}

impl WorkerPane {
  #[must_use]
  pub fn new(active_session_id: String, name: String, state: WorkerRunState, theme: Theme) -> Self {
    let mut view = Box::new(AgentView::new(theme));
    view.splash_suppressed = true;
    Self {
      active_session_id,
      name,
      state,
      mode: PaneMode::Docked,
      attach: Attach::Pending(Vec::new()),
      view,
      streaming_index: None,
      adopted_index: None,
    }
  }

  pub fn attached(&mut self, result: Result<serde_json::Value, String>) {
    let snapshot = result.and_then(|data| {
      let data = attach_data_from_response(data).map_err(|error| format!("{error:#}"))?;
      reconstruct(&data).map_err(|error| error.to_string())
    });
    let rebuilt = match snapshot {
      Ok(rebuilt) => rebuilt,
      Err(error) => {
        self.attach = Attach::Failed(error);
        return;
      }
    };
    let buffered = match std::mem::replace(
      &mut self.attach,
      Attach::Live {
        sequence: rebuilt.last_event_sequence,
      },
    ) {
      Attach::Pending(buffered) => buffered,
      Attach::Live { .. } | Attach::Failed(_) => Vec::new(),
    };
    self.view.chat = rebuilt.chat;
    self.streaming_index = rebuilt
      .open_message
      .filter(|index| self.view.resume_streaming_entry(*index));
    self.adopted_index = self.streaming_index;
    self.view.working = None;
    if rebuilt.turn_running {
      self.loader(TurnPhase::Requesting);
    }
    for (sequence, update) in buffered {
      self.apply(sequence, update);
    }
  }

  pub fn apply(&mut self, sequence: u64, update: TurnUpdate) {
    match &mut self.attach {
      Attach::Pending(buffered) => {
        if buffered.len() < ATTACH_BUFFER_MAX {
          buffered.push((sequence, update));
        }
        return;
      }
      Attach::Live { sequence: seen } => {
        if sequence != 0 {
          if sequence <= *seen {
            return;
          }
          *seen = sequence;
        }
      }
      Attach::Failed(_) => return,
    }
    self.fold(update);
  }

  fn fold(&mut self, update: TurnUpdate) {
    match update {
      TurnUpdate::RunStarted | TurnUpdate::TurnStarted => {
        self.loader(TurnPhase::Requesting);
      }
      TurnUpdate::UserMessage(text) => self.view.push_entry(ChatEntry::User { text }),
      TurnUpdate::CustomRow(entry) | TurnUpdate::RetryOutcomeRow(entry) => {
        self.view.push_entry(entry);
      }
      TurnUpdate::AssistantMessage {
        message,
        streaming,
        stream_event,
        output_tokens: _,
      } => self.assistant(&message, streaming, stream_event.as_ref()),
      TurnUpdate::ToolExecutionStart {
        tool_call_id,
        tool_name,
        args,
      } => {
        crate::transcript::snapshot::apply_tool_execution_start(
          &mut self.view,
          &tool_call_id,
          &tool_name,
          args,
        );
        self.loader(TurnPhase::RunningTool);
      }
      TurnUpdate::ToolExecutionUpdate {
        tool_call_id,
        partial,
      } => self.tool_result(&tool_call_id, &partial, false, true),
      TurnUpdate::ToolExecutionEnd {
        tool_call_id,
        result,
        is_error,
      } => {
        self.tool_result(&tool_call_id, &result, is_error, false);
        self.loader(TurnPhase::Requesting);
      }
      TurnUpdate::TurnEnded { .. } => self.end_open_message(),
      TurnUpdate::Idle => {
        self.end_open_message();
        self.view.stop_loader();
      }
      TurnUpdate::SessionInfoChanged { .. }
      | TurnUpdate::ServiceTierChanged { .. }
      | TurnUpdate::AutoRetryStart { .. }
      | TurnUpdate::AutoRetryEnd { .. }
      | TurnUpdate::CompactionStart { .. }
      | TurnUpdate::CompactionSummaryDelta { .. }
      | TurnUpdate::CompactionEnd { .. }
      | TurnUpdate::PromptProgress(_)
      | TurnUpdate::MemoryUpdate(_)
      | TurnUpdate::UnknownEffectsUpdate(_)
      | TurnUpdate::RunReport(_)
      | TurnUpdate::LoopUpdate(_)
      | TurnUpdate::BudgetUpdate(_)
      | TurnUpdate::PlanUsage(_)
      | TurnUpdate::CheckUpdate { .. }
      | TurnUpdate::AcceptanceUpdate(_)
      | TurnUpdate::QueueUpdated(_)
      | TurnUpdate::BashStart { .. }
      | TurnUpdate::BashOutput { .. }
      | TurnUpdate::BashEnd { .. }
      | TurnUpdate::StatusUpdate => {}
    }
  }

  fn end_open_message(&mut self) {
    self.adopted_index = None;
    if let Some(index) = self.streaming_index.take() {
      self.view.end_streaming_entry(index);
    }
  }

  fn assistant(
    &mut self,
    message: &eukhe_types::ai::AssistantMessage,
    streaming: bool,
    stream_event: Option<&StreamUpdate>,
  ) {
    let (blocks, tool_calls) = crate::transcript::snapshot::assistant_message_parts(message);
    let has_tool_calls = !tool_calls.is_empty();
    let starts = matches!(stream_event, Some(StreamUpdate::Start));
    let adopted = starts
      && self
        .adopted_index
        .take()
        .is_some_and(|index| self.streaming_index == Some(index));
    if starts
      && (adopted
        || !matches!(
            self.streaming_index.and_then(|index| self.view.chat.get(index)),
            Some(ChatEntry::Assistant(open)) if open.streaming
        ))
    {
      self.end_open_message();
    }
    let error = if streaming {
      None
    } else {
      crate::transcript::snapshot::assistant_error_row(message, &tool_calls)
    };
    let open = self.streaming_index.and_then(|index| {
      let ChatEntry::Assistant(entry) = self.view.chat.get_mut(index)? else {
        return None;
      };
      Some((index, entry))
    });
    match open {
      Some((index, entry)) => {
        entry.blocks = blocks;
        entry.has_tool_calls = has_tool_calls;
        entry.streaming = streaming;
        if let Some(error) = error {
          entry.error = Some(error.text);
          entry.aborted = error.aborted;
        }
        self.view.mark_entry_stale(index);
      }
      None if !blocks.is_empty() || error.is_some() => {
        self.view.push_entry(ChatEntry::Assistant(Box::new(
          crate::transcript::chat::AssistantMessage {
            blocks,
            has_tool_calls,
            streaming,
            aborted: error.as_ref().is_some_and(|error| error.aborted),
            error: error.map(|error| error.text),
          },
        )));
        self.streaming_index = Some(self.view.chat.len() - 1);
      }
      None => {}
    }
    for (id, name, args) in &tool_calls {
      crate::transcript::snapshot::apply_streamed_tool_card(&mut self.view, id, name, args);
    }
    if streaming {
      self.loader(TurnPhase::Writing);
    } else {
      self.streaming_index = None;
    }
  }

  fn tool_result(
    &mut self,
    tool_call_id: &str,
    result: &eukhe_types::daemon::ToolOutput,
    is_error: bool,
    partial: bool,
  ) {
    let Some((index, card)) =
      self
        .view
        .chat
        .iter_mut()
        .enumerate()
        .rev()
        .find_map(|(index, entry)| {
          let ChatEntry::Tool(card) = entry else {
            return None;
          };
          (card.id == tool_call_id && !card.is_aborted()).then_some((index, card))
        })
    else {
      return;
    };
    let result = ToolResultView::new(card.name.as_str(), result, is_error);
    let now = std::time::Instant::now();
    let taken = std::mem::take(&mut **card);
    **card = taken.apply_result(result, partial, now);
    self.view.mark_entry_stale(index);
  }

  fn loader(&mut self, phase: TurnPhase) {
    if let Some(working) = &mut self.view.working {
      working.phase = phase;
    } else {
      self.view.start_loader(
        WorkingState {
          phase,
          message: None,
          download: false,
          tokens: 0,
          elapsed_secs: 0,
        },
        std::time::Instant::now(),
      );
    }
  }

  #[must_use]
  pub fn working(&self) -> bool {
    self.view.working.is_some()
  }

  pub(crate) fn render(&mut self, look: &PaneLook<'_>, width: usize, rows: usize) -> Vec<Line> {
    if rows == 0 || width == 0 {
      return Vec::new();
    }
    let theme = look.theme;
    self.view.pulse_frame = look.pulse_frame;
    self.view.detail = look.detail;
    let mut out = vec![self.header(theme, look.hint)];
    let body_rows = rows - 1;
    let body = match &self.attach {
      Attach::Pending(_) => vec![vec![Span::styled(
        " attaching to the worker...",
        theme.fg_style(ThemeColor::Dim),
      )]],
      Attach::Failed(error) => vec![vec![Span::styled(
        format!(" the worker pane could not attach: {error}"),
        theme.fg_style(ThemeColor::Error),
      )]],
      Attach::Live { .. } => self.view.render_last_rows(width, body_rows),
    };
    out.extend(body.into_iter().take(body_rows));
    out.resize_with(rows, Vec::new);
    out
      .into_iter()
      .map(|line| {
        pad_line(
          truncate_line(&line, width, crate::render::glyphs::ELLIPSIS),
          width,
        )
      })
      .collect()
  }

  fn header(&self, theme: &Theme, hint: &str) -> Line {
    let (state, color) = match self.state {
      WorkerRunState::Running => ("running", ThemeColor::Success),
      WorkerRunState::Paused => ("paused", ThemeColor::Warning),
      WorkerRunState::Idle => ("idle", ThemeColor::Muted),
      WorkerRunState::Finished => ("finished", ThemeColor::Success),
      WorkerRunState::Failed => ("failed", ThemeColor::Error),
      WorkerRunState::Cancelled => ("cancelled", ThemeColor::Dim),
      WorkerRunState::Stopped => ("stopped", ThemeColor::Dim),
    };
    vec![
      Span::raw(" "),
      Span::styled(
        self.name.clone(),
        theme
          .fg_style(ThemeColor::Accent)
          .add_modifier(Modifier::BOLD),
      ),
      Span::styled(crate::render::glyphs::SEP, theme.fg_style(ThemeColor::Dim)),
      Span::styled(state, theme.fg_style(color)),
      Span::styled(format!("  {hint}"), theme.fg_style(ThemeColor::Dim)),
    ]
  }
}

pub(crate) struct PaneLook<'a> {
  pub(crate) theme: &'a Theme,
  pub(crate) pulse_frame: usize,
  pub(crate) detail: crate::transcript::chat::Detail,
  pub(crate) hint: &'a str,
}

pub(crate) fn pane_rows(view: &mut AgentView, width: usize, rows: usize) -> Vec<Line> {
  let Some(mut pane) = view.worker_pane.take() else {
    return Vec::new();
  };
  let kb = view.editor.keybindings();
  let hint = match pane.mode {
    PaneMode::Full => format!("{}: back", kb.key_label_or("app.input.clear", "Esc")),
    PaneMode::Docked | PaneMode::Hidden => format!(
      "{}: hide - {}: full",
      kb.key_text("app.worker.toggle"),
      kb.key_text("app.worker.full")
    ),
  };
  let look = PaneLook {
    theme: &view.theme,
    pulse_frame: view.pulse_frame,
    detail: view.detail,
    hint: &hint,
  };
  let out = pane.render(&look, width, rows);
  view.worker_pane = Some(pane);
  out
}

pub(crate) fn beside(
  main: Vec<Line>,
  pane: Vec<Line>,
  main_width: usize,
  theme: &Theme,
) -> Vec<Line> {
  let rows = main.len().max(pane.len());
  let mut pane = pane.into_iter();
  let mut main = main.into_iter();
  (0..rows)
    .map(|_| {
      let mut line = pad_line(
        truncate_line(
          &main.next().unwrap_or_default(),
          main_width,
          crate::render::glyphs::ELLIPSIS,
        ),
        main_width,
      );
      line.push(Span::styled(
        crate::render::glyphs::BAR,
        theme.fg_style(ThemeColor::Dim),
      ));
      line.extend(pane.next().unwrap_or_default());
      line
    })
    .collect()
}

#[cfg(test)]
mod tests;
