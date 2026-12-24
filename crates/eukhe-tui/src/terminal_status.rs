use std::borrow::Cow;
use std::collections::BTreeSet;

use base64::Engine;
use eukhe_types::daemon::agent_tree::TreeStatus;

use crate::activity::AgentActivity;
use crate::agents_panel::AgentRow;
use crate::chat::{ChatEntry, MessageBlock, StatusKind};
use crate::view::AgentView;

const APP: &str = "eukhe";
pub(crate) const MSG_MAX: usize = 160;
const TITLE_MAX: usize = 192;
const SEGMENT_MAX: usize = 32;
const ID_MAX: usize = 128;
const ID_DEPTH_MAX: usize = 8;
const CHILDREN_MAX: usize = 63;
const ELLIPSIS: char = '\u{2026}';

const PROGRESS_BUSY: &str = "\x1b]9;4;3;0\x07";
const PROGRESS_CLEAR: &str = "\x1b]9;4;0;0\x07";

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Text<'a>(Cow<'a, str>);

impl<'a> Text<'a> {
  pub(crate) fn line(raw: &'a str, max: usize) -> Option<Self> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
      return None;
    }
    if trimmed.len() <= max && !trimmed.chars().any(char::is_control) {
      return Some(Text(Cow::Borrowed(trimmed)));
    }
    let mut line = String::with_capacity(trimmed.len().min(max));
    for word in trimmed
      .split(|c: char| c.is_control() || c.is_whitespace())
      .filter(|word| !word.is_empty())
    {
      if !line.is_empty() {
        line.push(' ');
      }
      line.push_str(word);
      if line.len() > max {
        break;
      }
    }
    if line.is_empty() {
      return None;
    }
    if line.len() > max {
      let mut end = max - ELLIPSIS.len_utf8();
      while !line.is_char_boundary(end) {
        end -= 1;
      }
      line.truncate(end);
      line.truncate(line.trim_end().len());
      line.push(ELLIPSIS);
    }
    Some(Text(Cow::Owned(line)))
  }

  const fn fixed(text: &'static str) -> Text<'static> {
    Text(Cow::Borrowed(text))
  }

  pub(crate) fn into_owned(self) -> Text<'static> {
    Text(Cow::Owned(self.0.into_owned()))
  }

  fn borrowed(&self) -> Text<'_> {
    Text(Cow::Borrowed(&self.0))
  }

  fn as_str(&self) -> &str {
    &self.0
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
  Permission,
  Question,
  Auth,
}

impl Kind {
  fn wire(self) -> &'static str {
    match self {
      Kind::Permission => "permission",
      Kind::Question => "question",
      Kind::Auth => "auth",
    }
  }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum State<'a> {
  Idle,
  Working { msg: Option<Text<'a>> },
  Blocked { kind: Kind, msg: Text<'a> },
  Done { msg: Text<'a> },
  Error { msg: Text<'a> },
}

impl State<'_> {
  pub(crate) fn into_owned(self) -> State<'static> {
    match self {
      State::Idle => State::Idle,
      State::Working { msg } => State::Working {
        msg: msg.map(Text::into_owned),
      },
      State::Blocked { kind, msg } => State::Blocked {
        kind,
        msg: msg.into_owned(),
      },
      State::Done { msg } => State::Done {
        msg: msg.into_owned(),
      },
      State::Error { msg } => State::Error {
        msg: msg.into_owned(),
      },
    }
  }

  fn wire(&self) -> (&'static str, Option<Kind>, Option<&Text<'_>>) {
    match self {
      State::Idle => ("idle", None, None),
      State::Working { msg } => ("working", None, msg.as_ref()),
      State::Blocked { kind, msg } => ("blocked", Some(*kind), Some(msg)),
      State::Done { msg } => ("done", None, Some(msg)),
      State::Error { msg } => ("error", None, Some(msg)),
    }
  }

  fn lasts_past_exit(&self) -> bool {
    match self {
      State::Idle | State::Done { .. } | State::Error { .. } => true,
      State::Working { .. } | State::Blocked { .. } => false,
    }
  }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct RecordId(String);

impl RecordId {
  fn of_segments(segments: &[String]) -> Option<Self> {
    if segments.is_empty() || segments.len() > ID_DEPTH_MAX {
      return None;
    }
    let id = segments.join("/");
    (id.len() <= ID_MAX).then_some(RecordId(id))
  }

  fn is_within(&self, parent: &RecordId) -> bool {
    self
      .0
      .strip_prefix(parent.0.as_str())
      .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
  }
}

fn segment(name: &str) -> String {
  let segment: String = name
    .chars()
    .map(|c| match c {
      'A'..='Z' | 'a'..='z' | '0'..='9' | '_' | '.' | '+' | '-' => c,
      _ => '-',
    })
    .take(SEGMENT_MAX)
    .collect();
  if segment.is_empty() {
    "agent".to_owned()
  } else {
    segment
  }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ChildRecord {
  id: RecordId,
  title: Text<'static>,
}

#[derive(Debug, Clone, Copy)]
pub(crate) enum Status<'r> {
  Root(&'r State<'r>),
  Child(&'r ChildRecord),
  Clear(&'r RecordId),
  ClearAll,
}

#[cfg(test)]
fn report(status: &Status<'_>) -> String {
  let mut out = String::new();
  push_report(&mut out, status);
  out
}

fn push_report(out: &mut String, status: &Status<'_>) {
  out.push_str("\x1b]7501;state=");
  match status {
    Status::Root(state) => {
      let (name, kind, message) = state.wire();
      out.push_str(name);
      if let Some(kind) = kind {
        out.push_str(":kind=");
        out.push_str(kind.wire());
      }
      out.push_str(":app=");
      out.push_str(APP);
      if let Some(message) = message {
        out.push_str(":msg=");
        base64::engine::general_purpose::STANDARD.encode_string(message.as_str(), out);
      }
    }
    Status::Child(child) => {
      out.push_str("working:id=");
      out.push_str(&child.id.0);
      out.push_str(":app=");
      out.push_str(APP);
      out.push_str(":title=");
      base64::engine::general_purpose::STANDARD.encode_string(child.title.as_str(), out);
    }
    Status::Clear(id) => {
      out.push_str("clear:id=");
      out.push_str(&id.0);
    }
    Status::ClearAll => out.push_str("clear"),
  }
  out.push_str("\x1b\\");
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TerminalProgress {
  Shown,
  Off,
}

impl TerminalProgress {
  pub(crate) fn of_setting(shown: bool) -> Self {
    if shown {
      TerminalProgress::Shown
    } else {
      TerminalProgress::Off
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Progress {
  #[default]
  Cleared,
  Busy,
}

impl Progress {
  fn of(state: &State<'_>, setting: TerminalProgress) -> Self {
    match (setting, state) {
      (TerminalProgress::Shown, State::Working { .. }) => Progress::Busy,
      (TerminalProgress::Off, State::Working { .. })
      | (_, State::Idle | State::Blocked { .. } | State::Done { .. } | State::Error { .. }) => {
        Progress::Cleared
      }
    }
  }

  fn sequence(self) -> &'static str {
    match self {
      Progress::Cleared => PROGRESS_CLEAR,
      Progress::Busy => PROGRESS_BUSY,
    }
  }
}

#[derive(Debug)]
pub(crate) enum Family {
  Unchanged,
  Now(Vec<ChildRecord>),
}

#[derive(Debug, Clone, Copy)]
pub(crate) enum Leave<'a> {
  Process { last_run: Option<&'a RunEnd> },
  Handoff,
}

#[derive(Debug, Default)]
pub(crate) struct Reporter {
  root: Option<State<'static>>,
  children: Vec<ChildRecord>,
  progress: Progress,
}

impl Reporter {
  pub(crate) fn step(
    self,
    root: State<'_>,
    family: Family,
    setting: TerminalProgress,
  ) -> (Self, String) {
    let mut out = String::new();
    let children = match family {
      Family::Unchanged => self.children,
      Family::Now(children) => {
        let cleared: Vec<&RecordId> = self
          .children
          .iter()
          .filter(|old| !children.iter().any(|new| new.id == old.id))
          .map(|old| &old.id)
          .collect();
        for id in &cleared {
          push_report(&mut out, &Status::Clear(id));
        }
        for child in &children {
          let stale =
            cleared.iter().any(|id| child.id.is_within(id)) || !self.children.contains(child);
          if stale {
            push_report(&mut out, &Status::Child(child));
          }
        }
        children
      }
    };
    let progress = Progress::of(&root, setting);
    let root = if self.root.as_ref() == Some(&root) {
      self.root
    } else {
      push_report(&mut out, &Status::Root(&root));
      Some(root.into_owned())
    };
    if progress != self.progress {
      out.push_str(progress.sequence());
    }
    (
      Reporter {
        root,
        children,
        progress,
      },
      out,
    )
  }

  pub(crate) fn leave(self, leave: Leave<'_>) -> String {
    let mut out = String::new();
    match leave {
      Leave::Process { last_run } => {
        let settled = self.root.as_ref().is_none_or(State::lasts_past_exit);
        if let Some(last) = last_run.map(RunEnd::state) {
          if settled && self.root.as_ref() != Some(&last) {
            push_report(&mut out, &Status::Root(&last));
          }
        }
      }
      Leave::Handoff => push_report(&mut out, &Status::ClearAll),
    }
    if self.progress == Progress::Busy {
      out.push_str(PROGRESS_CLEAR);
    }
    out
  }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum RunEnd {
  Answered(Text<'static>),
  Failed(Text<'static>),
  Interrupted,
}

impl RunEnd {
  pub(crate) fn state(&self) -> State<'_> {
    match self {
      RunEnd::Answered(msg) => State::Done {
        msg: msg.borrowed(),
      },
      RunEnd::Failed(msg) => State::Error {
        msg: msg.borrowed(),
      },
      RunEnd::Interrupted => State::Idle,
    }
  }
}

const TURN_FINISHED: Text<'static> = Text::fixed("Turn finished");
const TURN_FAILED: Text<'static> = Text::fixed("Turn failed");

pub(crate) fn run_end(chat: &[ChatEntry]) -> RunEnd {
  for entry in chat.iter().rev() {
    match entry {
      ChatEntry::User { .. } => break,
      ChatEntry::Assistant(message) if message.aborted => return RunEnd::Interrupted,
      ChatEntry::Assistant(message) => {
        if let Some(error) = &message.error {
          return RunEnd::Failed(owned_line(error).unwrap_or(TURN_FAILED));
        }
        if let Some(line) = message.blocks.iter().rev().find_map(|block| match block {
          MessageBlock::Text(text) => last_line(text),
          MessageBlock::Thinking(_) => None,
        }) {
          return RunEnd::Answered(line);
        }
      }
      ChatEntry::Status {
        text,
        kind: StatusKind::Error,
      } => return RunEnd::Failed(owned_line(text).unwrap_or(TURN_FAILED)),
      ChatEntry::Status { .. }
      | ChatEntry::SlashCommand { .. }
      | ChatEntry::CompactionSummary { .. }
      | ChatEntry::Tool(_)
      | ChatEntry::AgentMessage(_)
      | ChatEntry::SkillInvocation(_)
      | ChatEntry::InjectedPrompt(_)
      | ChatEntry::BashExecution(_)
      | ChatEntry::ShellCompletion(_)
      | ChatEntry::RefinementOutcome(_)
      | ChatEntry::CustomPanel(_)
      | ChatEntry::ChatView(_)
      | ChatEntry::Swarm(_)
      | ChatEntry::TurnFooter(_) => {}
    }
  }
  RunEnd::Answered(TURN_FINISHED)
}

fn owned_line(text: &str) -> Option<Text<'static>> {
  Text::line(text, MSG_MAX).map(Text::into_owned)
}

fn last_line(text: &str) -> Option<Text<'static>> {
  text
    .lines()
    .rev()
    .map(str::trim)
    .find(|line| !line.is_empty() && !line.starts_with("```"))
    .and_then(owned_line)
}

pub(crate) fn first_line(text: &str) -> Option<Text<'_>> {
  text
    .lines()
    .map(str::trim)
    .find(|line| !line.is_empty())
    .and_then(|line| Text::line(line, MSG_MAX))
}

pub(crate) fn blocked(view: &AgentView) -> Option<State<'_>> {
  let (kind, msg, fallback) = if let Some(confirm) = &view.confirm {
    (Kind::Permission, confirm.question(), "Confirm")
  } else if let Some(panel) = &view.auth_panel {
    (Kind::Auth, panel.title(), "Login")
  } else {
    let question = view.tree_selector.as_ref()?.question()?;
    (Kind::Question, question, question)
  };
  Some(State::Blocked {
    kind,
    msg: Text::line(msg, MSG_MAX).unwrap_or(Text(Cow::Borrowed(fallback))),
  })
}

pub(crate) fn child_records(agents: &[AgentRow]) -> Vec<ChildRecord> {
  let mut ancestors: Vec<String> = Vec::new();
  let mut taken: BTreeSet<RecordId> = BTreeSet::new();
  let mut records = Vec::new();
  for row in agents {
    ancestors.truncate(row.line.depth.saturating_sub(1));
    let own = unique_segment(&ancestors, &row.line.name, &taken);
    ancestors.push(own);
    let Some(id) = RecordId::of_segments(&ancestors) else {
      continue;
    };
    taken.insert(id.clone());
    if records.len() < CHILDREN_MAX && runs(row) {
      if let Some(title) = Text::line(&row.line.name, TITLE_MAX) {
        records.push(ChildRecord {
          id,
          title: title.into_owned(),
        });
      }
    }
  }
  records.sort_by(|a, b| a.id.cmp(&b.id));
  records
}

fn runs(row: &AgentRow) -> bool {
  let active = match row.activity {
    AgentActivity::Idle => false,
    AgentActivity::Working { .. }
    | AgentActivity::Parked(_)
    | AgentActivity::Waiting(_)
    | AgentActivity::Background { .. } => true,
  };
  let running = match row.status {
    TreeStatus::Running => true,
    TreeStatus::Finished | TreeStatus::Failed | TreeStatus::Cancelled => false,
  };
  running && active
}

fn unique_segment(ancestors: &[String], name: &str, taken: &BTreeSet<RecordId>) -> String {
  let base = segment(name);
  let free = |candidate: &str| {
    let mut path = ancestors.to_vec();
    path.push(candidate.to_owned());
    RecordId::of_segments(&path).is_none_or(|id| !taken.contains(&id))
  };
  if free(&base) {
    return base;
  }
  let mut n: usize = 2;
  loop {
    let suffix = format!("+{n}");
    let mut candidate = base.clone();
    candidate.truncate(SEGMENT_MAX - suffix.len());
    candidate.push_str(&suffix);
    if free(&candidate) {
      return candidate;
    }
    n += 1;
  }
}

#[cfg(test)]
mod tests;
