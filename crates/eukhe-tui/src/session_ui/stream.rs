use super::{AgentView, SessionUi, Value, WorkingState};
use crate::activity::TurnPhase;
use crate::gen_speed::format_rate;
use crate::glyphs::WARN;

#[derive(Debug, Default)]
pub(super) struct LoaderTokenTracker {
  completed_tokens: u64,
  streaming_usage: u64,
  streaming_counted: u64,
}

impl LoaderTokenTracker {
  fn reset(&mut self) {
    self.completed_tokens = 0;
    self.start_message();
  }

  pub(super) fn start_message(&mut self) {
    self.streaming_usage = 0;
    self.streaming_counted = 0;
  }

  pub(super) fn apply_streaming(&mut self, usage_output: u64, counted: Option<u64>) -> u64 {
    self.streaming_usage = usage_output;
    if let Some(counted) = counted {
      self.streaming_counted = counted;
    }
    self.current()
  }

  pub(super) fn settle(&mut self, usage_output: u64) {
    self.completed_tokens += if usage_output > 0 {
      usage_output
    } else {
      self.streaming_counted
    };
    self.start_message();
  }

  pub(super) fn streaming_tokens(&self) -> u64 {
    self.streaming_usage.max(self.streaming_counted)
  }

  fn current(&self) -> u64 {
    self.completed_tokens + self.streaming_tokens()
  }
}

#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub(super) struct SpeedStats {
  tokens: u64,
  duration_ms: i64,
  samples: u32,
}

impl SpeedStats {
  fn average_rate(&self) -> f64 {
    self.tokens as f64 / (self.duration_ms as f64 / 1000.0)
  }
}

impl SessionUi {
  pub(super) fn sync_speed(&self, view: &mut AgentView) {
    view.chrome.speed = if view.show_speed {
      self.speed_clock.phase().cloned()
    } else {
      None
    };
  }

  pub(crate) fn start_loader(&mut self, view: &mut AgentView, phase: TurnPhase) {
    self.start_loader_at(view, phase, std::time::Instant::now());
  }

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

  pub(crate) fn enter_phase(&mut self, view: &mut AgentView, phase: TurnPhase) {
    match &mut view.working {
      Some(working) => {
        working.phase = phase;
        working.download = false;
      }
      None => self.start_loader(view, phase),
    }
  }

  pub(crate) fn stop_loader(view: &mut AgentView) {
    view.stop_loader();
  }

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

pub(super) fn already_running_warning(
  keybindings: &crate::keybindings::KeybindingsManager,
) -> String {
  let key = keybindings.key_label_or("app.clear", "Ctrl+C");
  format!("{WARN} A bash command is already running. Press {key} to cancel it first.")
}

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
mod streaming_tray_hint_tests {
  use super::streaming_tray_hint;
  use crate::keybindings::{KeybindingsConfig, KeybindingsManager, HOST_ALT_LABEL};

  #[test]
  fn the_hint_names_the_follow_up_key_over_a_draft() {
    let kb = KeybindingsManager::new();
    assert_eq!(
      streaming_tray_hint(&kb, true, "a draft in the editor"),
      Some(format!("{HOST_ALT_LABEL}+Enter to queue message")),
      "the default binding renders the TS sentence"
    );
  }

  #[test]
  fn idle_or_empty_draft_shows_no_hint() {
    let kb = KeybindingsManager::new();
    assert_eq!(streaming_tray_hint(&kb, false, "draft"), None);
    assert_eq!(streaming_tray_hint(&kb, true, ""), None);
    assert_eq!(streaming_tray_hint(&kb, true, "   "), None);
  }

  #[test]
  fn the_hint_spells_a_rebound_follow_up_key() {
    let mut config = KeybindingsConfig::new();
    config.insert(
      "app.message.followUp".to_string(),
      vec!["ctrl+q".to_string()],
    );
    let kb = KeybindingsManager::with_user_bindings(&config);
    assert_eq!(
      streaming_tray_hint(&kb, true, "draft"),
      Some("Ctrl+Q to queue message".to_string()),
      "the hint follows the effective binding"
    );
  }
}

#[cfg(test)]
mod loader_token_tests {
  use super::{format_rate, LoaderTokenTracker, SpeedStats};

  #[test]
  fn coalesced_frames_count_from_the_message_not_deltas() {
    let mut tracker = LoaderTokenTracker::default();
    tracker.reset();
    assert_eq!(tracker.apply_streaming(0, Some(115)), 115);
    assert_eq!(tracker.apply_streaming(0, None), 115);
    assert_eq!(tracker.apply_streaming(600, Some(130)), 600);
    tracker.settle(600);
    assert_eq!(tracker.current(), 600);
  }

  #[test]
  fn settle_without_usage_banks_the_last_count() {
    let mut tracker = LoaderTokenTracker::default();
    tracker.reset();
    assert_eq!(tracker.apply_streaming(0, Some(116)), 116);
    tracker.settle(0);
    assert_eq!(tracker.current(), 116);
  }

  #[test]
  fn message_start_resets_the_live_state_and_agent_start_the_run() {
    let mut tracker = LoaderTokenTracker::default();
    tracker.reset();
    assert_eq!(tracker.apply_streaming(0, Some(229)), 229);
    tracker.settle(0);
    tracker.start_message();
    assert_eq!(tracker.apply_streaming(50, Some(2)), 279);
    tracker.settle(50);
    assert_eq!(tracker.current(), 279);
    tracker.reset();
    assert_eq!(tracker.current(), 0);
  }

  #[test]
  fn format_rate_matches_the_ts_boundaries() {
    assert_eq!(format_rate(150.0), "150");
    assert_eq!(format_rate(100.0), "100");
    assert_eq!(format_rate(99.96), "100.0");
    assert_eq!(format_rate(12.34), "12.3");
    assert_eq!(format_rate(0.5), "0.5");
  }

  #[test]
  fn speed_stats_average_rate_sums_tokens_over_spans() {
    let mut stats = SpeedStats {
      tokens: 300,
      duration_ms: 1500,
      samples: 1,
    };
    assert!((stats.average_rate() - 200.0).abs() < f64::EPSILON);
    stats.tokens += 100;
    stats.duration_ms += 500;
    assert!((stats.average_rate() - 200.0).abs() < f64::EPSILON);
  }
}
