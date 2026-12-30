use crate::preferences::theme::{Theme, ThemeColor};
use crate::render::width::{pad_line, truncate_line};
use crate::Line;
use eukhe_types::daemon::QueuedItem;
use eukhe_types::input_origin::{InputOrigin, Report};

#[cfg(test)]
mod tests;

pub const STEERING_LABEL: &str = "Steering";
pub const FOLLOW_UP_LABEL: &str = "Follow-up";
pub const STARTING_LABEL: &str = "Starting";

#[derive(Debug, Clone, Copy)]
enum InternalPromptOrigin {
  AgentMessage,
  Heartbeat,
  ChildStatus,
  Other,
}

fn internal_origin(origin: &InputOrigin) -> Option<InternalPromptOrigin> {
  match origin {
    InputOrigin::User => None,
    InputOrigin::Report {
      report: Report::AgentMessage { .. },
    } => Some(InternalPromptOrigin::AgentMessage),
    InputOrigin::Report {
      report: Report::Heartbeat { .. },
    } => Some(InternalPromptOrigin::Heartbeat),
    InputOrigin::Report {
      report: Report::ChildExited { .. } | Report::ChildStopped { .. } | Report::ChildFailed { .. },
    } => Some(InternalPromptOrigin::ChildStatus),
    InputOrigin::Goal { .. }
    | InputOrigin::Loop { .. }
    | InputOrigin::Autonomous { .. }
    | InputOrigin::Director
    | InputOrigin::QuotaResume
    | InputOrigin::CompactionResume
    | InputOrigin::RestartResume
    | InputOrigin::Report {
      report: Report::BashDone { .. } | Report::JobSettled { .. },
    } => Some(InternalPromptOrigin::Other),
  }
}

#[derive(Debug, Default)]
struct CondensedCounts {
  agent_messages: usize,
  heartbeats: usize,
  child_status: usize,
  other: usize,
}

impl CondensedCounts {
  fn total(&self) -> usize {
    self.agent_messages + self.heartbeats + self.child_status + self.other
  }

  fn row_text(&self) -> String {
    let mut parts = [
      (self.agent_messages, InternalPromptOrigin::AgentMessage),
      (self.heartbeats, InternalPromptOrigin::Heartbeat),
      (self.child_status, InternalPromptOrigin::ChildStatus),
      (self.other, InternalPromptOrigin::Other),
    ]
    .into_iter()
    .filter(|(count, _)| *count > 0)
    .map(|(count, origin)| {
      let name = match origin {
        InternalPromptOrigin::AgentMessage => "agent message",
        InternalPromptOrigin::Heartbeat => "heartbeat",
        InternalPromptOrigin::ChildStatus => "child status notice",
        InternalPromptOrigin::Other => "other internal prompt",
      };
      let plural = crate::transcript::memory_block::plural_suffix(count as u64);
      format!("{count} {name}{plural}")
    })
    .collect::<Vec<_>>();
    let last = parts.len() - 1;
    if last > 0 {
      parts[last] = format!("and {}", parts[last]);
    }
    let list_separator = if parts.len() == 2 { " " } else { ", " };
    format!("{} queued", parts.join(list_separator))
  }
}

fn condensed_counts(queue: &QueuedMessages) -> Option<CondensedCounts> {
  let mut counts = CondensedCounts::default();
  for (_, item) in queued_items(queue) {
    if let Some(origin) = internal_origin(&item.origin) {
      match origin {
        InternalPromptOrigin::AgentMessage => counts.agent_messages += 1,
        InternalPromptOrigin::Heartbeat => counts.heartbeats += 1,
        InternalPromptOrigin::ChildStatus => counts.child_status += 1,
        InternalPromptOrigin::Other => counts.other += 1,
      }
    }
  }
  (counts.total() > 0).then_some(counts)
}

fn queued_items(queue: &QueuedMessages) -> impl Iterator<Item = (QueueLane, &QueuedItem)> {
  queue
    .steering
    .iter()
    .map(|item| (QueueLane::Steering, item))
    .chain(
      queue
        .follow_ups
        .iter()
        .map(|item| (QueueLane::FollowUp, item)),
    )
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct QueuedMessages {
  pub steering: Vec<QueuedItem>,
  pub follow_ups: Vec<QueuedItem>,
  pub starting: Option<String>,
}

impl QueuedMessages {
  #[must_use]
  pub fn is_empty(&self) -> bool {
    self.steering.is_empty() && self.follow_ups.is_empty()
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QueueLane {
  Steering,
  FollowUp,
}

impl QueueLane {
  #[must_use]
  pub fn wire_name(&self) -> &'static str {
    match self {
      QueueLane::Steering => "steering",
      QueueLane::FollowUp => "followUp",
    }
  }

  #[must_use]
  pub fn display_name(&self) -> &'static str {
    match self {
      QueueLane::Steering => "steering",
      QueueLane::FollowUp => "follow-up",
    }
  }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueueSelectionItem {
  pub lane: QueueLane,
  pub index: usize,
  pub text: String,
  pub internal: bool,
}

#[must_use]
pub fn render_queue(
  theme: &Theme,
  queue: &QueuedMessages,
  browse_key: &str,
  width: usize,
) -> Vec<Line> {
  if queue.is_empty() && queue.starting.is_none() {
    return Vec::new();
  }
  let mut rows = vec![Vec::new()];
  if let Some(starting) = queue.starting.as_deref() {
    rows.push(preview_row(theme, STARTING_LABEL, starting, width));
  }
  for (lane, item) in queued_items(queue) {
    if internal_origin(&item.origin).is_none() {
      let label = match lane {
        QueueLane::Steering => STEERING_LABEL,
        QueueLane::FollowUp => FOLLOW_UP_LABEL,
      };
      rows.push(preview_row(theme, label, &item.text, width));
    }
  }
  if let Some(counts) = condensed_counts(queue) {
    rows.push(condensed_row(theme, &counts, width));
  }
  if queue.is_empty() {
    return rows;
  }
  let hint = format!(
    "{}{browse_key} to browse and edit queued messages",
    crate::render::glyphs::BRANCH
  );
  let hint_line: crate::Line = vec![
    crate::Span::raw(" ".repeat(width.min(1))),
    crate::Span::styled(hint, theme.fg_style(ThemeColor::Dim)),
  ];
  rows.push(pad_line(
    truncate_line(
      &hint_line,
      width.saturating_sub(1),
      crate::render::glyphs::ELLIPSIS,
    ),
    width,
  ));
  rows
}

#[must_use]
pub fn browse_header_text(selected: &QueueSelectionItem, key_display: &QueueBrowseKeys) -> String {
  if selected.internal {
    return format!(
      "{} {} - {}/{} browse - read-only internal prompt",
      selected.lane.display_name(),
      selected.index + 1,
      key_display.navigate_older,
      key_display.navigate_newer,
    );
  }
  format!(
    "{} {} - {}/{} browse - {}/{} reorder - enter steers - {} queues - empty deletes",
    selected.lane.display_name(),
    selected.index + 1,
    key_display.navigate_older,
    key_display.navigate_newer,
    key_display.move_earlier,
    key_display.move_later,
    key_display.follow_up,
  )
}

#[derive(Debug, Clone)]
pub struct QueueBrowseKeys {
  pub navigate_older: String,
  pub navigate_newer: String,
  pub move_earlier: String,
  pub move_later: String,
  pub follow_up: String,
}

fn preview_row(theme: &Theme, label: &str, message: &str, width: usize) -> Line {
  let text = if let Some((first_line, _)) = message.split_once('\n') {
    first_line
  } else {
    message
  };
  let padding_x = width.min(1);
  let mut line: crate::Line = vec![crate::Span::raw(" ".repeat(padding_x))];
  line.extend(crate::input::prompt_highlight::style_queued_message_preview(theme, text, label));
  pad_line(
    truncate_line(
      &line,
      width.saturating_sub(1),
      crate::render::glyphs::ELLIPSIS,
    ),
    width,
  )
}

fn condensed_row(theme: &Theme, counts: &CondensedCounts, width: usize) -> Line {
  let line: crate::Line = vec![
    crate::Span::raw(" ".repeat(width.min(1))),
    crate::Span::styled(counts.row_text(), theme.fg_style(ThemeColor::Dim)),
  ];
  pad_line(
    truncate_line(
      &line,
      width.saturating_sub(1),
      crate::render::glyphs::ELLIPSIS,
    ),
    width,
  )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QueueBrowseDirection {
  Older,
  Newer,
}

#[derive(Debug, Default)]
pub struct QueueSelection {
  items: Vec<QueueSelectionItem>,
  cursor: Option<usize>,
  draft: String,
  has_stashed_draft: bool,
}

impl QueueSelection {
  #[must_use]
  pub fn selected(&self) -> Option<&QueueSelectionItem> {
    self.cursor.and_then(|cursor| self.items.get(cursor))
  }

  #[must_use]
  pub fn is_browsing(&self) -> bool {
    self.cursor.is_some()
  }

  #[must_use]
  pub fn has_draft(&self) -> bool {
    self.has_stashed_draft
  }

  pub fn browse(
    &mut self,
    queue: &QueuedMessages,
    draft: &str,
    direction: QueueBrowseDirection,
  ) -> Option<String> {
    match (self.cursor, direction) {
      (None, QueueBrowseDirection::Newer) => None,
      (None, QueueBrowseDirection::Older) => {
        self.items = flatten(queue);
        if self.items.is_empty() {
          return None;
        }
        if !self.has_stashed_draft {
          self.draft = draft.to_string();
          self.has_stashed_draft = true;
        }
        let last = self.items.len() - 1;
        self.cursor = Some(last);
        self.items.get(last).map(|item| item.text.clone())
      }
      (Some(cursor), direction) => {
        let next = match direction {
          QueueBrowseDirection::Older => cursor.checked_sub(1),
          QueueBrowseDirection::Newer => Some(cursor + 1),
        };
        match next {
          None => None,
          Some(next) if next > self.items.len() - 1 => Some(self.reset()),
          Some(next) => {
            self.cursor = Some(next);
            self.items.get(next).map(|item| item.text.clone())
          }
        }
      }
    }
  }

  pub fn refresh_at(
    &mut self,
    queue: &QueuedMessages,
    lane: QueueLane,
    index: usize,
    expected_text: &str,
  ) -> Option<String> {
    self.items = flatten(queue);
    let cursor = match lane {
      QueueLane::Steering => Some(index),
      QueueLane::FollowUp => queue.steering.len().checked_add(index),
    };
    let selected = cursor.and_then(|cursor| self.items.get(cursor));
    if selected
      .is_some_and(|item| item.lane == lane && item.index == index && item.text == expected_text)
    {
      self.cursor = cursor;
      None
    } else {
      Some(self.reset())
    }
  }

  pub fn reset(&mut self) -> String {
    self.cursor = None;
    self.has_stashed_draft = false;
    std::mem::take(&mut self.draft)
  }
}

pub fn mirror_lane_move(queue: &mut QueuedMessages, lane: QueueLane, index: usize, target: i64) {
  if target < 0 {
    return;
  }
  let target = target as usize;
  let lane_items = match lane {
    QueueLane::Steering => &mut queue.steering,
    QueueLane::FollowUp => &mut queue.follow_ups,
  };
  if index < lane_items.len() && target < lane_items.len() && index != target {
    lane_items.swap(index, target);
  }
}

fn flatten(queue: &QueuedMessages) -> Vec<QueueSelectionItem> {
  let lane_items = |lane: QueueLane, items: &[QueuedItem]| {
    items
      .iter()
      .enumerate()
      .map(|(index, item)| QueueSelectionItem {
        lane,
        index,
        text: item.text.clone(),
        internal: internal_origin(&item.origin).is_some(),
      })
      .collect::<Vec<_>>()
  };
  let mut items = lane_items(QueueLane::Steering, &queue.steering);
  items.extend(lane_items(QueueLane::FollowUp, &queue.follow_ups));
  items
}
