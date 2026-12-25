use super::{AgentView, SessionUi, Value, WorkingState};
use crate::activity::TurnPhase;
use crate::gen_speed::format_rate;
use crate::glyphs::WARN;

/// The loader's token accounting (TS `AgentActivityTracker`): the live
/// count is completed-message output tokens plus max(reported usage, the
/// worker's count of the streamed content), reported monotonically within
/// a run. The live count derives from the streamed message itself -- never
/// from per-delta sums -- because the worker coalesces provider deltas into
/// latest-snapshot frames and a delta sum would undercount.
#[derive(Debug, Default)]
pub(super) struct LoaderTokenTracker {
  /// Settled-message output tokens, banked at `message_end` (TS
  /// `completedTokens`).
  completed_tokens: u64,
  /// The streaming message's reported `usage.output` (TS
  /// `streamingUsageTokens`).
  streaming_usage: u64,
  /// The streaming message's output tokens as the worker last counted
  /// them (`message_update.outputTokens`, kept between counted frames).
  streaming_counted: u64,
}

impl LoaderTokenTracker {
  /// TS `agent_start`/`reset`: a fresh run counts from zero.
  fn reset(&mut self) {
    self.completed_tokens = 0;
    self.start_message();
  }

  /// TS `message_start` (assistant): the new message's live state starts
  /// empty -- its reported usage only counts from the first update.
  pub(super) fn start_message(&mut self) {
    self.streaming_usage = 0;
    self.streaming_counted = 0;
  }

  /// TS `message_update`: adopt the message's reported usage and, on a
  /// frame the worker counted at, its output tokens; returns the live
  /// count.
  pub(super) fn apply_streaming(&mut self, usage_output: u64, counted: Option<u64>) -> u64 {
    self.streaming_usage = usage_output;
    if let Some(counted) = counted {
      self.streaming_counted = counted;
    }
    self.current()
  }

  /// TS `message_end`: bank the message's tokens into the completed
  /// count (authoritative usage when reported, else the worker's last
  /// count) and clear the live state.
  pub(super) fn settle(&mut self, usage_output: u64) {
    self.completed_tokens += if usage_output > 0 {
      usage_output
    } else {
      self.streaming_counted
    };
    self.start_message();
  }

  /// The streaming message's output so far: max(reported usage, the
  /// worker's count).
  pub(super) fn streaming_tokens(&self) -> u64 {
    self.streaming_usage.max(self.streaming_counted)
  }

  /// TS `currentTokens`: completed tokens plus the streaming message's
  /// output so far.
  fn current(&self) -> u64 {
    self.completed_tokens + self.streaming_tokens()
  }
}

/// Per-session output tok/sec accumulation for `/speed` (TS `speedStats`):
/// output tokens and wall-clock spans summed over the session's completed
/// responses.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub(super) struct SpeedStats {
  tokens: u64,
  duration_ms: i64,
  samples: u32,
}

impl SpeedStats {
  /// The session-average rate in tok/s over the accumulated span (TS
  /// `speedStats.tokens / (speedStats.durationMs / 1000)`).
  fn average_rate(&self) -> f64 {
    self.tokens as f64 / (self.duration_ms as f64 / 1000.0)
  }
}

impl SessionUi {
  /// Show the speed clock's phase on the status line, or nothing while
  /// `terminal.showSpeed` is off.
  pub(super) fn sync_speed(&self, view: &mut AgentView) {
    view.chrome.speed = if view.show_speed {
      self.speed_clock.phase().cloned()
    } else {
      None
    };
  }

  /// The working loader starts at `phase` with a zero token count (TS
  /// `agent_start` resets the tracker), anchored at this instant.
  pub(crate) fn start_loader(&mut self, view: &mut AgentView, phase: TurnPhase) {
    self.start_loader_at(view, phase, std::time::Instant::now());
  }

  /// [`Self::start_loader`] with an explicit anchor: the live paths
  /// pass now (the submit, the engine start); the rebuild path
  /// passes the LAST HUMAN PROMPT's instant (the operator's
  /// 2026-09-28 rule: the timer never resets on a view
  /// transition -- an agents-view round trip re-attaches mid-turn
  /// and the clock keeps counting from the prompt that started the
  /// turn).
  pub(crate) fn start_loader_at(
    &mut self,
    view: &mut AgentView,
    phase: TurnPhase,
    since: std::time::Instant,
  ) {
    view.start_loader(
      WorkingState {
        phase,
        message: None,
        download: false,
        tokens: 0,
        elapsed_secs: 0,
      },
      since,
    );
    self.working_tokens.reset();
  }

  /// Move the turn's loader to `phase`. A loader already up keeps its
  /// clock and its token count: one turn runs from the Enter that sent
  /// it through its admission, every model request and tool round, its
  /// retries and compactions, so the elapsed time never restarts inside
  /// it. Without a loader one starts now at `phase`.
  pub(crate) fn enter_phase(&mut self, view: &mut AgentView, phase: TurnPhase) {
    match &mut view.working {
      Some(working) => {
        working.phase = phase;
        working.download = false;
      }
      None => self.start_loader(view, phase),
    }
  }

  /// Take the loader down (the turn and everything it ran settled); a
  /// reply still showing at its pace keeps the row up until all its
  /// text shows (`AgentView::stop_loader`).
  pub(crate) fn stop_loader(view: &mut AgentView) {
    view.stop_loader();
  }

  /// Update the loader's phase from one provider stream event
  /// (TS `AgentActivityTracker`: thinking/text/toolcall events switch the
  /// label and direction). Token counting lives in
  /// [`Self::track_stream_tokens`]: the event's own delta is only the
  /// last of possibly many coalesced provider deltas, so the message --
  /// not the delta -- carries the token truth.
  pub(crate) fn track_stream_activity(
    event: &eukhe_types::daemon::StreamUpdate,
    view: &mut AgentView,
  ) {
    use eukhe_types::daemon::StreamUpdate;
    let phase = match event {
      StreamUpdate::ThinkingStart | StreamUpdate::ThinkingDelta { .. } => TurnPhase::Thinking,
      StreamUpdate::TextStart | StreamUpdate::TextDelta { .. } => TurnPhase::Writing,
      StreamUpdate::ToolcallStart | StreamUpdate::ToolcallDelta { .. } => TurnPhase::WritingCode,
      StreamUpdate::Start
      | StreamUpdate::TextEnd
      | StreamUpdate::ThinkingEnd
      | StreamUpdate::ToolcallEnd
      | StreamUpdate::Message => return,
    };
    if let Some(working) = &mut view.working {
      working.phase = phase;
      working.download = true;
    }
  }

  /// `/speed on/off`: toggles the footer tok/sec readout for this
  /// session (TS `setSpeedDisplay`): the flag lives on the client;
  /// disabling clears the stats and the row (TS `resetSpeedStats`), and
  /// the status row reports the TS wording either way.
  pub(crate) fn set_speed_display(&mut self, enabled: bool, view: &mut AgentView) {
    self.speed_display_enabled = enabled;
    if !enabled {
      self.speed_stats = None;
      view.chrome.speed_text = None;
    }
    let status = if enabled {
      "Speed display on -- footer shows output tok/s per model response and a session average"
    } else {
      "Speed display off"
    };
    self.note(status, view);
  }

  /// Updates the footer tok/sec readout from a completed assistant
  /// message (TS `recordSpeedSample`): output tokens over the
  /// wall-clock span from the message timestamp (set at provider stream
  /// start) to this `message_end` arrival. Timestamps keep the span true
  /// even when buffered session events replay back-to-back on attach.
  /// Aborted/failed responses and samples without a finite positive
  /// span or token count are skipped: some providers only fill usage at
  /// stream end, so they never produce a bogus rate.
  pub(crate) fn record_speed_sample(
    &mut self,
    message: &eukhe_types::ai::AssistantMessage,
    view: &mut AgentView,
  ) {
    use eukhe_types::ai::StopReason;
    if !self.speed_display_enabled {
      return;
    }
    match message.stop_reason {
      StopReason::Aborted | StopReason::Error => return,
      StopReason::Stop | StopReason::Length | StopReason::ToolUse => {}
    }
    let Ok(timestamp) = i64::try_from(message.timestamp) else {
      return;
    };
    let duration_ms = crate::agents_view_state::now_ms() as i64 - timestamp;
    let output_tokens = message.usage.output;
    if duration_ms <= 0 || output_tokens == 0 {
      return;
    }
    let stats = self.speed_stats.get_or_insert_with(SpeedStats::default);
    stats.tokens += output_tokens;
    stats.duration_ms += duration_ms;
    stats.samples += 1;
    let last = format_rate(output_tokens as f64 / (duration_ms as f64 / 1000.0));
    let average = format_rate(stats.average_rate());
    view.chrome.speed_text = Some(if stats.samples > 1 {
      format!("{last} tok/s - avg {average}")
    } else {
      format!("{last} tok/s")
    });
  }
}

/// The streaming follow-up hint (TS `getTrayOverrideLabel`'s streaming
/// arm): `<followUp> to queue message` -- the tray override while the agent
/// streams and a draft sits in the editor (an empty draft or an idle
/// session shows nothing; the Ctrl+C exit hint outranks it at the call
/// site, TS `isCtrlCExitHintVisible()`'s early return).
pub(super) fn streaming_tray_hint(
  keybindings: &crate::keybindings::KeybindingsManager,
  turn_active: bool,
  draft: &str,
) -> Option<String> {
  if !turn_active || draft.trim().is_empty() {
    return None;
  }
  let follow_up = keybindings
    .first_label("app.message.followUp")
    .unwrap_or_default();
  Some(format!("{follow_up} to queue message"))
}

/// TS `isBashRunning` guard's warning: the clear key (app.clear) cancels
/// the running user command, spelled through the effective keybindings.
pub(super) fn already_running_warning(
  keybindings: &crate::keybindings::KeybindingsManager,
) -> String {
  let key = keybindings.key_label_or("app.clear", "Ctrl+C");
  // TS `showWarning` renders `! ${message}`: the prefix travels with the
  // row text (the StatusKind tier is color only).
  format!("{WARN} A bash command is already running. Press {key} to cancel it first.")
}

/// TS `formatResumeHint` (resume-hint.ts): the post-exit hint names how to
/// resume the session just left, as one SGR line in the `theme`'s dim
/// color (the composition root prints it as it is). Ephemeral (no session
/// file) and unflushed empty sessions are omitted -- neither can be
/// resumed. Persistence is lazy: a file that does not exist on disk
/// cannot be resumed either.
pub(crate) fn resume_hint_from_stats(stats: &Value, theme: &crate::theme::Theme) -> Option<String> {
  let session_id = stats.get("sessionId").and_then(Value::as_str)?;
  let session_file = stats.get("sessionFile").and_then(Value::as_str)?;
  let user_messages = stats
    .get("userMessages")
    .and_then(Value::as_u64)
    .unwrap_or_default();
  if session_file.is_empty() || user_messages == 0 || !std::path::Path::new(session_file).exists() {
    return None;
  }
  Some(crate::ansi::line_to_ansi(&[theme.fg(
    crate::theme::ThemeColor::Dim,
    format!("Resume this session with: eukhe --resume {session_id}"),
  )]))
}

#[cfg(test)]
#[path = "stream_streaming_tray_hint_tests_tests.rs"]
mod streaming_tray_hint_tests;

#[cfg(test)]
#[path = "stream_loader_token_tests_tests.rs"]
mod loader_token_tests;
