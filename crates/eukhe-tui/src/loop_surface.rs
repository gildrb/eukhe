use eukhe_types::loop_mode::{LoopCondition, LoopEvidence, LoopLimit, LoopPhase, LoopStatus};

/// The columns the condition part takes at most: a longer command is cut
/// with the ellipsis.
const CONDITION_MAX_WIDTH: usize = 40;

/// The status line's loop segment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoopLabel {
  pub text: String,
  /// A paused loop reads in the warning tone.
  pub paused: bool,
}

/// The loop's status-line label at `now_ms` (milliseconds since the
/// epoch): the phase, then the limit, the condition and the last check,
/// each when the loop has one. A session without a loop, or whose loop
/// ended, carries no label.
#[must_use]
pub fn tray_loop_label(status: &LoopStatus, now_ms: u64) -> Option<LoopLabel> {
  let state = &status.state;
  let phase = match state.phase {
    LoopPhase::Off | LoopPhase::Ended { .. } => return None,
    LoopPhase::Armed => "Loop: next prompt repeats",
    LoopPhase::Turn => "Loop running",
    LoopPhase::Judging => "Loop checking",
    LoopPhase::Paused => "Loop paused",
  };
  let mut parts = vec![phase.to_string()];
  parts.extend(limit_text(status, now_ms));
  parts.extend(state.condition.as_ref().map(condition_text));
  parts.extend(state.last_check.map(|check| check_text(check.evidence)));
  Some(LoopLabel {
    text: parts.join(" "),
    paused: state.phase == LoopPhase::Paused,
  })
}

/// `<remaining>/<initial>` of an iteration limit,
/// the time left of a duration.
fn limit_text(status: &LoopStatus, now_ms: u64) -> Option<String> {
  match status.limit? {
    LoopLimit::Iterations { iterations } => status
      .state
      .remaining
      .map(|remaining| format!("{remaining}/{iterations}")),
    LoopLimit::Duration { .. } => status
      .state
      .deadline_ms
      .map(|deadline| time_left(deadline.saturating_sub(now_ms))),
  }
}

/// `2h5m left`, `5m30s left`, `42s left`: the two largest units, a zero
/// smaller one dropped; a started second counts whole.
fn time_left(left_ms: u64) -> String {
  let total = left_ms.div_ceil(1_000);
  let (hours, minutes, seconds) = (total / 3_600, total % 3_600 / 60, total % 60);
  match (hours, minutes, seconds) {
    (0, 0, seconds) => format!("{seconds}s left"),
    (0, minutes, 0) => format!("{minutes}m left"),
    (0, minutes, seconds) => format!("{minutes}m{seconds}s left"),
    (hours, 0, _) => format!("{hours}h left"),
    (hours, minutes, _) => format!("{hours}h{minutes}m left"),
  }
}

/// `until: <command>` or `while: <command>`, for a stated condition
/// `until (judged): <text>` or `while (judged): <text>`, on one line, cut
/// to the part's width.
fn condition_text(condition: &LoopCondition) -> String {
  let label = match (condition.until, condition.stated) {
    (true, false) => "until",
    (false, false) => "while",
    (true, true) => "until (judged)",
    (false, true) => "while (judged)",
  };
  let command = condition
    .command
    .split(|c: char| c.is_whitespace() || c.is_control())
    .filter(|word| !word.is_empty())
    .collect::<Vec<_>>()
    .join(" ");
  let room = CONDITION_MAX_WIDTH - label.len() - 2;
  format!("{label}: {}", truncate_plain(&command, room))
}

/// `truncateToWidth` over unstyled text with the default `...` ellipsis.
fn truncate_plain(text: &str, width: usize) -> String {
  let line: crate::Line = vec![crate::Span::raw(text.to_string())];
  crate::width::truncate_line(&line, width, crate::glyphs::ELLIPSIS)
    .iter()
    .map(|span| span.content.as_str())
    .collect::<String>()
}

/// What the last check of the condition showed.
fn check_text(evidence: LoopEvidence) -> String {
  match evidence {
    LoopEvidence::Exited { code } => format!("last: exit {code}"),
    LoopEvidence::NoStatus => "last: no status".to_string(),
    LoopEvidence::TimedOut => "last: timed out".to_string(),
    LoopEvidence::SpawnFailed => "last: could not run".to_string(),
    LoopEvidence::Cancelled => "last: cancelled".to_string(),
    LoopEvidence::Ruled { met: true } => "last: judged met".to_string(),
    LoopEvidence::Ruled { met: false } => "last: judged not met".to_string(),
    LoopEvidence::Unruled => "last: judge could not decide".to_string(),
  }
}

/// The session view's loop state: the current `loop_update` payload.
#[derive(Debug, Default)]
pub struct LoopView {
  pub status: LoopStatus,
}

impl LoopView {
  /// Seed the state from an attach snapshot (`state.loop`).
  pub fn seed(&mut self, status: LoopStatus) {
    self.status = status;
  }

  /// Apply one `loop_update`: `true` when the status changed.
  pub fn apply_update(&mut self, status: LoopStatus) -> bool {
    if self.status == status {
      return false;
    }
    self.status = status;
    true
  }
}

#[cfg(test)]
#[path = "loop_surface_tests.rs"]
mod tests;
