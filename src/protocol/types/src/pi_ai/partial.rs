use std::fmt;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use super::content::AssistantContentBlock;
use super::event::AssistantMessageEvent;
use super::message::AssistantMessage;

#[derive(Clone)]
pub struct Partial(Arc<Mutex<Live>>);

struct Live {
  message: AssistantMessage,
  growing: Vec<(usize, String)>,
  streaming: bool,
}

pub struct StreamingPartial(Partial);

fn block_text(message: &mut AssistantMessage, index: usize) -> Option<&mut Arc<str>> {
  match message.content.get_mut(index)? {
    AssistantContentBlock::Text(text) => Some(&mut text.text),
    AssistantContentBlock::Thinking(thinking) => Some(&mut thinking.thinking),
    AssistantContentBlock::ToolCall(_) => None,
  }
}

impl Live {
  fn materialize(&mut self) {
    if self.streaming {
      for (index, bytes) in &self.growing {
        let Some(text) = block_text(&mut self.message, *index) else {
          continue;
        };
        if text.len() != bytes.len() {
          *text = Arc::from(bytes.as_str());
        }
      }
    }
  }
}

impl StreamingPartial {
  #[must_use]
  pub fn new(partial: Partial) -> Self {
    Self(partial)
  }

  #[must_use]
  pub fn partial(&self) -> Partial {
    self.0.clone()
  }

  pub fn publish(&self, output: &AssistantMessage, event: &AssistantMessageEvent) {
    let mut live = self.0.lock();
    if !live.streaming || !update_block(&mut live.message, output, event) {
      live.message.clone_from(output);
    }
    live.streaming = true;
    if let AssistantMessageEvent::TextDelta {
      content_index,
      delta,
      ..
    }
    | AssistantMessageEvent::ThinkingDelta {
      content_index,
      delta,
      ..
    } = event
    {
      if let Some((_, text)) = live.growing.iter_mut().find(|(i, _)| i == content_index) {
        text.push_str(delta);
      } else if let Some(prefix) = block_text(&mut live.message, *content_index) {
        let mut text = String::with_capacity(prefix.len() + delta.len());
        text.push_str(prefix);
        text.push_str(delta);
        live.growing.push((*content_index, text));
      }
    }
  }

  pub fn flush(&self, output: &mut AssistantMessage) {
    let mut live = self.0.lock();
    live.materialize();
    let Live {
      growing,
      message,
      streaming,
    } = &mut *live;
    for (index, bytes) in growing.drain(..) {
      if let Some(target) = block_text(output, index) {
        *target = if *streaming {
          block_text(message, index).map_or_else(|| bytes.into(), |text| Arc::clone(text))
        } else {
          bytes.into()
        };
      }
    }
  }
}

impl Partial {
  #[must_use]
  pub fn new(message: AssistantMessage) -> Self {
    Self(Arc::new(Mutex::new(Live {
      message,
      growing: Vec::new(),
      streaming: false,
    })))
  }

  fn lock(&self) -> MutexGuard<'_, Live> {
    self.0.lock().unwrap_or_else(PoisonError::into_inner)
  }

  pub fn read<R>(&self, read: impl FnOnce(&AssistantMessage) -> R) -> R {
    let mut live = self.lock();
    live.materialize();
    read(&live.message)
  }

  #[must_use]
  pub fn content_is_empty(&self) -> bool {
    self.lock().message.content.is_empty()
  }

  #[must_use]
  pub fn snapshot(&self) -> AssistantMessage {
    self.read(AssistantMessage::clone)
  }

  pub fn replace(&self, output: &AssistantMessage) {
    let mut live = self.lock();
    live.streaming = false;
    live.message.clone_from(output);
  }

  pub fn publish(&self, output: &AssistantMessage, event: &AssistantMessageEvent) {
    let mut live = self.lock();
    live.materialize();
    live.streaming = false;
    if !update_block(&mut live.message, output, event) {
      live.message.clone_from(output);
    }
    debug_assert!(
      live.message == *output,
      "a {} event changed the partial outside its block",
      event.type_name()
    );
  }
}

fn update_block(
  shared: &mut AssistantMessage,
  output: &AssistantMessage,
  event: &AssistantMessageEvent,
) -> bool {
  match event {
    AssistantMessageEvent::TextDelta { content_index, .. }
    | AssistantMessageEvent::ThinkingDelta { content_index, .. }
    | AssistantMessageEvent::ToolCallDelta { content_index, .. } => {
      grow(shared, output, *content_index)
    }
    AssistantMessageEvent::Start { .. }
    | AssistantMessageEvent::PromptProgress { .. }
    | AssistantMessageEvent::TextStart { .. }
    | AssistantMessageEvent::TextEnd { .. }
    | AssistantMessageEvent::ThinkingStart { .. }
    | AssistantMessageEvent::ThinkingEnd { .. }
    | AssistantMessageEvent::ToolCallStart { .. }
    | AssistantMessageEvent::ToolCallEnd { .. }
    | AssistantMessageEvent::Done { .. }
    | AssistantMessageEvent::Error { .. } => false,
  }
}

fn grow(shared: &mut AssistantMessage, output: &AssistantMessage, index: usize) -> bool {
  if shared.content.len() != output.content.len() {
    return false;
  }
  let (Some(target), Some(source)) = (shared.content.get_mut(index), output.content.get(index))
  else {
    return false;
  };
  match (target, source) {
    (AssistantContentBlock::Text(target), AssistantContentBlock::Text(source)) => {
      target.text = Arc::clone(&source.text);
      assign(&mut target.text_signature, &source.text_signature);
      assign(&mut target.cache_breakpoint, &source.cache_breakpoint);
    }
    (AssistantContentBlock::Thinking(target), AssistantContentBlock::Thinking(source)) => {
      target.thinking = Arc::clone(&source.thinking);
      assign(&mut target.thinking_signature, &source.thinking_signature);
      target.redacted = source.redacted;
    }
    (AssistantContentBlock::ToolCall(target), AssistantContentBlock::ToolCall(source)) => {
      assign(target, source);
    }
    (
      AssistantContentBlock::Text(_)
      | AssistantContentBlock::Thinking(_)
      | AssistantContentBlock::ToolCall(_),
      AssistantContentBlock::Text(_)
      | AssistantContentBlock::Thinking(_)
      | AssistantContentBlock::ToolCall(_),
    ) => return false,
  }
  let AssistantMessage {
    content: _,
    api,
    provider,
    model,
    response_model,
    response_id,
    provider_thinking_level,
    thinking_level,
    diagnostics,
    usage,
    stop_reason,
    deferred,
    error_message,
    raw_stop_reason,
    end_turn,
    timestamp,
    duration_ms,
    timing,
  } = output;
  assign(&mut shared.api, api);
  assign(&mut shared.provider, provider);
  assign(&mut shared.model, model);
  assign(&mut shared.response_model, response_model);
  assign(&mut shared.response_id, response_id);
  assign(&mut shared.provider_thinking_level, provider_thinking_level);
  assign(&mut shared.thinking_level, thinking_level);
  assign(&mut shared.diagnostics, diagnostics);
  assign(&mut shared.usage, usage);
  assign(&mut shared.stop_reason, stop_reason);
  assign(&mut shared.deferred, deferred);
  assign(&mut shared.error_message, error_message);
  assign(&mut shared.raw_stop_reason, raw_stop_reason);
  shared.end_turn = *end_turn;
  shared.timestamp = *timestamp;
  shared.duration_ms = *duration_ms;
  shared.timing = *timing;
  true
}

fn assign<T: PartialEq + Clone>(target: &mut T, source: &T) {
  if target != source {
    target.clone_from(source);
  }
}

impl From<AssistantMessage> for Partial {
  fn from(message: AssistantMessage) -> Self {
    Self::new(message)
  }
}

impl PartialEq for Partial {
  fn eq(&self, other: &Self) -> bool {
    if Arc::ptr_eq(&self.0, &other.0) {
      return true;
    }
    let other = other.snapshot();
    self.read(|this| *this == other)
  }
}

impl fmt::Debug for Partial {
  fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
    self.read(|message| message.fmt(formatter))
  }
}

impl Serialize for Partial {
  fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
    self.read(|message| message.serialize(serializer))
  }
}

impl<'de> Deserialize<'de> for Partial {
  fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
    AssistantMessage::deserialize(deserializer).map(Self::new)
  }
}
