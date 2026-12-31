use std::collections::VecDeque;

use super::{AssistantMessageEvent, Partial};

pub(super) struct Backlog<T> {
  entries: Option<Box<dyn Entries<T>>>,
  create: fn() -> Box<dyn Entries<T>>,
}

impl<T> Backlog<T> {
  pub(super) fn new<Q: From<T> + Into<T> + Send + 'static>() -> Self {
    Self {
      entries: None,
      create: || Box::new(VecDeque::<Q>::new()),
    }
  }

  pub(super) fn len(&self) -> usize {
    self.entries.as_deref().map_or(0, Entries::len)
  }

  pub(super) fn push_back(&mut self, value: T) {
    self
      .entries
      .get_or_insert_with(self.create)
      .push_back(value);
  }

  pub(super) fn push_front(&mut self, value: T) {
    self
      .entries
      .get_or_insert_with(self.create)
      .push_front(value);
  }

  pub(super) fn pop_front(&mut self) -> Option<T> {
    self.entries.as_mut()?.pop_front()
  }

  pub(super) fn discard(&mut self) {
    self.entries = None;
  }
}

trait Entries<T>: Send {
  fn len(&self) -> usize;
  fn push_back(&mut self, value: T);
  fn push_front(&mut self, value: T);
  fn pop_front(&mut self) -> Option<T>;
}

impl<T, Q: From<T> + Into<T> + Send> Entries<T> for VecDeque<Q> {
  fn len(&self) -> usize {
    self.len()
  }

  fn push_back(&mut self, value: T) {
    self.push_back(value.into());
  }

  fn push_front(&mut self, value: T) {
    self.push_front(value.into());
  }

  fn pop_front(&mut self) -> Option<T> {
    self.pop_front().map(Into::into)
  }
}

pub(super) enum BufferedEvent {
  Text(usize, String, Partial),
  Thinking(usize, String, Partial),
  Tool(usize, String, Partial),
  Other(Box<AssistantMessageEvent>),
}

impl From<AssistantMessageEvent> for BufferedEvent {
  fn from(event: AssistantMessageEvent) -> Self {
    use AssistantMessageEvent as Event;
    match event {
      Event::TextDelta {
        content_index,
        delta,
        partial,
      } => Self::Text(content_index, delta, partial),
      Event::ThinkingDelta {
        content_index,
        delta,
        partial,
      } => Self::Thinking(content_index, delta, partial),
      Event::ToolCallDelta {
        content_index,
        delta,
        partial,
      } => Self::Tool(content_index, delta, partial),
      Event::Start { .. }
      | Event::PromptProgress { .. }
      | Event::TextStart { .. }
      | Event::TextEnd { .. }
      | Event::ThinkingStart { .. }
      | Event::ThinkingEnd { .. }
      | Event::ToolCallStart { .. }
      | Event::ToolCallEnd { .. }
      | Event::Done { .. }
      | Event::Error { .. } => Self::Other(Box::new(event)),
    }
  }
}

impl From<BufferedEvent> for AssistantMessageEvent {
  fn from(event: BufferedEvent) -> Self {
    match event {
      BufferedEvent::Text(content_index, delta, partial) => Self::TextDelta {
        content_index,
        delta,
        partial,
      },
      BufferedEvent::Thinking(content_index, delta, partial) => Self::ThinkingDelta {
        content_index,
        delta,
        partial,
      },
      BufferedEvent::Tool(content_index, delta, partial) => Self::ToolCallDelta {
        content_index,
        delta,
        partial,
      },
      BufferedEvent::Other(event) => *event,
    }
  }
}
