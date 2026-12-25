use std::collections::HashMap;
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use eukhe_types::pi_ai::{
  AssistantContentBlock, AssistantMessage, AssistantMessageEvent, JsonObject, JsonValue, Partial,
  StopReason, TextContent, ThinkingContent, ToolCall,
};

use super::js::{json_stringify, utf16_len};
use super::json_parse::{parse_streaming_json, parse_streaming_json_object};

// Mirrors the TS union by value; frames are moved into the persisted log once.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all_fields = "camelCase")]
pub enum AssistantMessageFrame {
  #[serde(rename = "start")]
  Start { partial: AssistantMessage },
  #[serde(rename = "text_start")]
  TextStart {
    content_index: usize,
    content: TextContent,
  },
  #[serde(rename = "text_delta")]
  TextDelta { content_index: usize, delta: String },
  #[serde(rename = "text_end")]
  TextEnd {
    content_index: usize,
    content: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    text_signature: Option<String>,
  },
  #[serde(rename = "thinking_start")]
  ThinkingStart {
    content_index: usize,
    content: ThinkingContent,
  },
  #[serde(rename = "thinking_delta")]
  ThinkingDelta { content_index: usize, delta: String },
  #[serde(rename = "thinking_end")]
  ThinkingEnd {
    content_index: usize,
    content: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    thinking_signature: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    redacted: Option<bool>,
  },
  #[serde(rename = "toolcall_start")]
  ToolCallStart {
    content_index: usize,
    tool_call: ToolCall,
  },
  #[serde(rename = "toolcall_checkpoint")]
  ToolCallCheckpoint { content_index: usize, json: String },
  #[serde(rename = "toolcall_delta")]
  ToolCallDelta { content_index: usize, delta: String },
  #[serde(rename = "toolcall_end")]
  ToolCallEnd {
    content_index: usize,
    id: String,
    name: String,
    arguments: JsonObject,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    thought_signature: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    namespace: Option<String>,
  },
}

impl AssistantMessageFrame {
  #[must_use]
  pub const fn type_name(&self) -> &'static str {
    match self {
      Self::Start { .. } => "start",
      Self::TextStart { .. } => "text_start",
      Self::TextDelta { .. } => "text_delta",
      Self::TextEnd { .. } => "text_end",
      Self::ThinkingStart { .. } => "thinking_start",
      Self::ThinkingDelta { .. } => "thinking_delta",
      Self::ThinkingEnd { .. } => "thinking_end",
      Self::ToolCallStart { .. } => "toolcall_start",
      Self::ToolCallCheckpoint { .. } => "toolcall_checkpoint",
      Self::ToolCallDelta { .. } => "toolcall_delta",
      Self::ToolCallEnd { .. } => "toolcall_end",
    }
  }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct AssistantMessageFrameError(pub String);

fn error(message: String) -> AssistantMessageFrameError {
  AssistantMessageFrameError(message)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BlockKind {
  Text,
  Thinking,
  ToolCall,
}

impl BlockKind {
  const fn as_str(self) -> &'static str {
    const NAMES: [&str; 3] = ["text", "thinking", "toolCall"];
    NAMES[self as usize]
  }
}

enum EncoderBlockState {
  Text(usize),
  Thinking(usize),
  CatchingUp { snapshot: String, json: String },
  StreamingTool,
}

impl EncoderBlockState {
  const fn kind(&self) -> BlockKind {
    match self {
      Self::Text(_) => BlockKind::Text,
      Self::Thinking(_) => BlockKind::Thinking,
      Self::CatchingUp { .. } | Self::StreamingTool => BlockKind::ToolCall,
    }
  }
}

fn clone_text_content(content: &TextContent) -> TextContent {
  TextContent {
    text: content.text.clone(),
    text_signature: content.text_signature.clone(),
    cache_breakpoint: None,
  }
}

fn clone_start_message(message: &AssistantMessage) -> AssistantMessage {
  AssistantMessage {
    content: Vec::new(),
    api: message.api.clone(),
    provider: message.provider.clone(),
    model: Arc::clone(&message.model),
    response_model: message.response_model.clone(),
    response_id: message.response_id.clone(),
    provider_thinking_level: message.provider_thinking_level.clone(),
    thinking_level: None,
    diagnostics: message.diagnostics.clone(),
    usage: message.usage,
    stop_reason: StopReason::Pending,
    deferred: None,
    error_message: None,
    raw_stop_reason: None,
    end_turn: None,
    timestamp: message.timestamp,
    duration_ms: None,
    timing: None,
  }
}

fn block_frame(
  event: &AssistantMessageEvent,
  partial: &Partial,
  index: usize,
  encode: impl FnOnce(
    usize,
    &AssistantContentBlock,
  ) -> Result<AssistantMessageFrame, AssistantMessageFrameError>,
) -> Result<Option<AssistantMessageFrame>, AssistantMessageFrameError> {
  partial.read(|message| {
    let Some(block) = message.content.get(index) else {
      return Err(::core::convert::Into::into({
        error(format!(
          "{} event has no content block at index {index}",
          event.type_name()
        ))
      }));
    };
    encode(index, block).map(Some)
  })
}

fn wrong_block(
  event_type: &str,
  block: &AssistantContentBlock,
  content_index: usize,
) -> AssistantMessageFrameError {
  error(format!(
    "{event_type} event points to {} block at index {content_index}",
    block.type_name()
  ))
}

fn is_json_prefix(snapshot: &JsonValue, current: &JsonValue) -> bool {
  match (snapshot, current) {
    (JsonValue::String(snapshot), current) => current
      .as_str()
      .is_some_and(|current| current.starts_with(snapshot.as_str())),
    (JsonValue::Array(snapshot), current) => current.as_array().is_some_and(|current| {
      snapshot.len() <= current.len()
        && snapshot
          .iter()
          .zip(current)
          .all(|(snapshot, current)| is_json_prefix(snapshot, current))
    }),
    (JsonValue::Object(snapshot), current) => current.as_object().is_some_and(|current| {
      snapshot.iter().all(|(key, value)| {
        current
          .get(key)
          .is_some_and(|current| is_json_prefix(value, current))
      })
    }),
    (JsonValue::Null | JsonValue::Bool(_) | JsonValue::Number(_), current) => snapshot == current,
  }
}

fn uncovered<'a>(delta: &'a str, remaining: &mut usize) -> Option<&'a str> {
  let mut chars = delta.chars();
  while *remaining > 0 {
    let width = chars.next()?.len_utf16();
    if width > *remaining {
      *remaining = 0;
      return Some(chars.as_str());
    }
    *remaining -= width;
  }
  let suffix = chars.as_str();
  (!suffix.is_empty()).then_some(suffix)
}

/// The phase of one assistant stream encoder.
enum EncoderPhase {
  /// Before the start event.
  BeforeStart,
  /// Between the start and terminal events.
  Streaming {
    blocks: HashMap<usize, EncoderBlockState>,
  },
  /// After the terminal event (done or error).
  Ended,
}

/// Encodes one assistant stream. Events may carry a live, advanced `partial`
/// (TS shares one accumulator), so per-block offsets avoid replaying deltas
/// already visible in a start snapshot.
pub struct AssistantMessageFrameEncoder {
  phase: EncoderPhase,
}

impl Default for AssistantMessageFrameEncoder {
  fn default() -> Self {
    Self::new()
  }
}

impl std::fmt::Debug for AssistantMessageFrameEncoder {
  fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    let (phase, open_blocks) = match &self.phase {
      EncoderPhase::BeforeStart => ("before_start", 0),
      EncoderPhase::Streaming { blocks } => ("streaming", blocks.len()),
      EncoderPhase::Ended => ("ended", 0),
    };
    formatter
      .debug_struct("AssistantMessageFrameEncoder")
      .field("phase", &phase)
      .field("open_blocks", &open_blocks)
      .finish()
  }
}

impl AssistantMessageFrameEncoder {
  #[must_use]
  pub fn new() -> Self {
    Self {
      phase: EncoderPhase::BeforeStart,
    }
  }

  /// # Errors
  #[allow(clippy::too_many_lines)] // One dispatch, with a snapshot only for starts and ends.
  pub fn encode(
    self,
    event: &AssistantMessageEvent,
  ) -> Result<(Option<AssistantMessageFrame>, Self), AssistantMessageFrameError> {
    let AssistantMessageFrameEncoder { phase } = self;
    match phase {
      EncoderPhase::Ended => Err(error(format!(
        "Assistant message event {} follows a terminal event",
        event.type_name()
      ))),
      EncoderPhase::BeforeStart => match event {
        AssistantMessageEvent::Start { partial } => Ok((
          Some(AssistantMessageFrame::Start {
            partial: partial.read(clone_start_message),
          }),
          Self {
            phase: EncoderPhase::Streaming {
              blocks: HashMap::new(),
            },
          },
        )),
        AssistantMessageEvent::Error { .. } => Ok((
          None,
          Self {
            phase: EncoderPhase::Ended,
          },
        )),
        _ => Err(error(format!(
          "Assistant message {} event appears before start",
          event.type_name()
        ))),
      },
      EncoderPhase::Streaming { mut blocks } => {
        let frame = match event {
          AssistantMessageEvent::Start { .. } => {
            return Err(error(
              "Assistant message stream contains more than one start event".to_owned(),
            ));
          }
          AssistantMessageEvent::Done { .. } | AssistantMessageEvent::Error { .. } => {
            return Ok((
              None,
              Self {
                phase: EncoderPhase::Ended,
              },
            ));
          }
          // Progress changes no block: the frame protocol has no frame
          // for it.
          AssistantMessageEvent::PromptProgress { .. } => None,
          AssistantMessageEvent::TextStart {
            content_index,
            partial,
          } => block_frame(event, partial, *content_index, |content_index, block| {
            let AssistantContentBlock::Text(content) = block else {
              return Err(wrong_block(event.type_name(), block, content_index));
            };
            start_block(
              &mut blocks,
              content_index,
              EncoderBlockState::Text(utf16_len(&content.text)),
            )?;
            Ok(AssistantMessageFrame::TextStart {
              content_index,
              content: clone_text_content(content),
            })
          })?,
          AssistantMessageEvent::TextDelta {
            content_index,
            delta,
            ..
          } => encode_delta(&mut blocks, *content_index, delta, BlockKind::Text)?,
          AssistantMessageEvent::TextEnd {
            content,
            content_index,
            partial,
          } => block_frame(event, partial, *content_index, |content_index, block| {
            let AssistantContentBlock::Text(block) = block else {
              return Err(wrong_block(event.type_name(), block, content_index));
            };
            open_block(&mut blocks, content_index, BlockKind::Text)?.remove();
            Ok(AssistantMessageFrame::TextEnd {
              content_index,
              content: content.clone(),
              text_signature: block.text_signature.clone(),
            })
          })?,
          AssistantMessageEvent::ThinkingStart {
            content_index,
            partial,
          } => block_frame(event, partial, *content_index, |content_index, block| {
            let AssistantContentBlock::Thinking(content) = block else {
              return Err(wrong_block(event.type_name(), block, content_index));
            };
            start_block(
              &mut blocks,
              content_index,
              EncoderBlockState::Thinking(utf16_len(&content.thinking)),
            )?;
            Ok(AssistantMessageFrame::ThinkingStart {
              content_index,
              content: content.clone(),
            })
          })?,
          AssistantMessageEvent::ThinkingDelta {
            content_index,
            delta,
            ..
          } => encode_delta(&mut blocks, *content_index, delta, BlockKind::Thinking)?,
          AssistantMessageEvent::ThinkingEnd {
            content,
            content_index,
            partial,
          } => block_frame(event, partial, *content_index, |content_index, block| {
            let AssistantContentBlock::Thinking(block) = block else {
              return Err(wrong_block(event.type_name(), block, content_index));
            };
            open_block(&mut blocks, content_index, BlockKind::Thinking)?.remove();
            Ok(AssistantMessageFrame::ThinkingEnd {
              content_index,
              content: content.clone(),
              thinking_signature: block.thinking_signature.clone(),
              redacted: block.redacted,
            })
          })?,
          AssistantMessageEvent::ToolCallStart {
            content_index,
            partial,
          } => block_frame(event, partial, *content_index, |content_index, block| {
            let AssistantContentBlock::ToolCall(content) = block else {
              return Err(wrong_block(event.type_name(), block, content_index));
            };
            let state = if content.arguments.is_empty() {
              EncoderBlockState::StreamingTool
            } else {
              EncoderBlockState::CatchingUp {
                snapshot: json_stringify(&JsonValue::Object(content.arguments.clone())),
                json: String::new(),
              }
            };
            start_block(&mut blocks, content_index, state)?;
            Ok(AssistantMessageFrame::ToolCallStart {
              content_index,
              tool_call: content.clone(),
            })
          })?,
          AssistantMessageEvent::ToolCallDelta {
            content_index,
            delta,
            ..
          } => encode_delta(&mut blocks, *content_index, delta, BlockKind::ToolCall)?,
          AssistantMessageEvent::ToolCallEnd {
            tool_call,
            content_index,
            partial,
          } => block_frame(event, partial, *content_index, |content_index, block| {
            let AssistantContentBlock::ToolCall(_) = block else {
              return Err(wrong_block(event.type_name(), block, content_index));
            };
            open_block(&mut blocks, content_index, BlockKind::ToolCall)?.remove();
            Ok(AssistantMessageFrame::ToolCallEnd {
              content_index,
              id: tool_call.id.clone(),
              name: tool_call.name.clone(),
              arguments: tool_call.arguments.clone(),
              thought_signature: tool_call.thought_signature.clone(),
              namespace: tool_call.namespace.clone(),
            })
          })?,
        };
        Ok((
          frame,
          Self {
            phase: EncoderPhase::Streaming { blocks },
          },
        ))
      }
    }
  }
}

fn start_block(
  blocks: &mut HashMap<usize, EncoderBlockState>,
  content_index: usize,
  state: EncoderBlockState,
) -> Result<(), AssistantMessageFrameError> {
  let std::collections::hash_map::Entry::Vacant(slot) = blocks.entry(content_index) else {
    return Err(error(format!(
      "Assistant message block {content_index} starts more than once"
    )));
  };
  slot.insert(state);
  Ok(())
}

fn open_block(
  blocks: &mut HashMap<usize, EncoderBlockState>,
  content_index: usize,
  kind: BlockKind,
) -> Result<
  std::collections::hash_map::OccupiedEntry<'_, usize, EncoderBlockState>,
  AssistantMessageFrameError,
> {
  let std::collections::hash_map::Entry::Occupied(slot) = blocks.entry(content_index) else {
    return Err(error(format!(
      "Assistant message {} block {content_index} has not started",
      kind.as_str()
    )));
  };
  let actual = slot.get().kind();
  if actual != kind {
    return Err(error(format!(
      "Assistant message block {content_index} is {}, not {}",
      actual.as_str(),
      kind.as_str()
    )));
  }
  Ok(slot)
}

fn encode_delta(
  blocks: &mut HashMap<usize, EncoderBlockState>,
  content_index: usize,
  delta: &str,
  kind: BlockKind,
) -> Result<Option<AssistantMessageFrame>, AssistantMessageFrameError> {
  use AssistantMessageFrame as Frame;
  use EncoderBlockState as State;

  let state = open_block(blocks, content_index, kind)?.into_mut();
  Ok(match state {
    State::Text(remaining) => uncovered(delta, remaining).map(|text| Frame::TextDelta {
      content_index,
      delta: text.to_owned(),
    }),
    State::Thinking(remaining) => uncovered(delta, remaining).map(|text| Frame::ThinkingDelta {
      content_index,
      delta: text.to_owned(),
    }),
    State::StreamingTool => (!delta.is_empty()).then(|| Frame::ToolCallDelta {
      content_index,
      delta: delta.to_owned(),
    }),
    State::CatchingUp { snapshot, json } => {
      json.push_str(delta);
      let arguments = parse_streaming_json(Some(json));
      // Legacy calls may extend the snapshot without matching it exactly.
      if json_stringify(&arguments) != *snapshot
        && !is_json_prefix(&parse_streaming_json(Some(snapshot)), &arguments)
      {
        return Ok(None);
      }
      let json = std::mem::take(json);
      *state = State::StreamingTool;
      (!json.is_empty()).then_some(Frame::ToolCallCheckpoint {
        content_index,
        json,
      })
    }
  })
}

struct Replay<'a> {
  prefix: usize,
  blocks: Vec<ReplayBlock<'a>>,
}

enum ReplayBlock<'a> {
  Text(&'a TextContent, String),
  Thinking(&'a ThinkingContent, String),
  ToolCall(&'a ToolCall, Option<String>),
  Ended(AssistantContentBlock),
}

impl ReplayBlock<'_> {
  fn invalid(
    &self,
    frame: &AssistantMessageFrame,
    index: usize,
    expected: BlockKind,
  ) -> AssistantMessageFrameError {
    let actual = match self {
      Self::Text(..) | Self::Ended(AssistantContentBlock::Text(_)) => BlockKind::Text,
      Self::Thinking(..) | Self::Ended(AssistantContentBlock::Thinking(_)) => BlockKind::Thinking,
      Self::ToolCall(..) | Self::Ended(AssistantContentBlock::ToolCall(_)) => BlockKind::ToolCall,
    };
    let tag = frame.type_name();
    if actual == expected {
      return error(format!(
        "{tag} frame follows the end of block at index {index}"
      ));
    }
    error(format!(
      "{tag} frame expected {} block at index {index}, found {}",
      expected.as_str(),
      actual.as_str()
    ))
  }

  fn finish(self) -> AssistantContentBlock {
    match self {
      Self::Text(start, delta) => AssistantContentBlock::Text(TextContent {
        text: combined_text(&start.text, delta),
        text_signature: start.text_signature.clone(),
        cache_breakpoint: start.cache_breakpoint,
      }),
      Self::Thinking(start, delta) => AssistantContentBlock::Thinking(ThinkingContent {
        thinking: combined_text(&start.thinking, delta),
        thinking_signature: start.thinking_signature.clone(),
        redacted: start.redacted,
      }),
      Self::ToolCall(start, json) => AssistantContentBlock::ToolCall(ToolCall {
        id: start.id.clone(),
        name: start.name.clone(),
        arguments: json.as_deref().map_or_else(
          || start.arguments.clone(),
          |text| parse_streaming_json_object(Some(text)),
        ),
        thought_signature: start.thought_signature.clone(),
        namespace: start.namespace.clone(),
      }),
      Self::Ended(content) => content,
    }
  }
}

fn combined_text(start: &Arc<str>, mut delta: String) -> Arc<str> {
  if delta.is_empty() {
    Arc::clone(start)
  } else {
    delta.insert_str(0, start);
    delta.into()
  }
}

impl<'a> Replay<'a> {
  fn append(
    &mut self,
    index: usize,
    block: ReplayBlock<'a>,
  ) -> Result<(), AssistantMessageFrameError> {
    let next = self.prefix + self.blocks.len();
    if index != next {
      let reason = if index < next {
        "already exists"
      } else {
        "would leave a gap"
      };
      return Err(error(format!(
        "Cannot start assistant message block at index {index}: {reason}"
      )));
    }
    self.blocks.push(block);
    Ok(())
  }

  fn block(
    &mut self,
    frame: &AssistantMessageFrame,
    index: usize,
  ) -> Result<&mut ReplayBlock<'a>, AssistantMessageFrameError> {
    index
      .checked_sub(self.prefix)
      .and_then(|offset| self.blocks.get_mut(offset))
      .ok_or_else(|| {
        error(format!(
          "{} frame has no started block at index {index}",
          frame.type_name()
        ))
      })
  }
}

/// # Errors
#[allow(clippy::too_many_lines)] // One arm per frame type, as in TS.
pub fn reduce_assistant_message_frames<'a>(
  frames: impl IntoIterator<Item = &'a AssistantMessageFrame>,
) -> Result<Option<AssistantMessage>, AssistantMessageFrameError> {
  use AssistantMessageFrame as Frame;
  use ReplayBlock::{Ended, Text, Thinking, ToolCall as Call};

  let mut frames = frames.into_iter();
  let Some(first) = frames.next() else {
    return Ok(None);
  };
  let Frame::Start { partial } = first else {
    if frames.any(|frame| matches!(frame, Frame::Start { .. })) {
      return Err(error(format!(
        "{} frame appears before the start frame",
        first.type_name()
      )));
    }
    return Ok(None);
  };
  let mut replay = Replay {
    prefix: partial.content.len(),
    blocks: Vec::new(),
  };
  for frame in frames {
    match frame {
      Frame::Start { .. } => {
        return Err(error(
          "Assistant message frame sequence contains more than one start frame".to_owned(),
        ))
      }
      Frame::TextStart {
        content_index,
        content,
      } => replay.append(*content_index, Text(content, String::new()))?,
      Frame::ThinkingStart {
        content_index,
        content,
      } => replay.append(*content_index, Thinking(content, String::new()))?,
      Frame::ToolCallStart {
        content_index,
        tool_call,
      } => replay.append(*content_index, Call(tool_call, None))?,
      Frame::TextDelta {
        content_index,
        delta,
      } => {
        let block = replay.block(frame, *content_index)?;
        let Text(_, buffer) = block else {
          return Err(block.invalid(frame, *content_index, BlockKind::Text));
        };
        buffer.push_str(delta);
      }
      Frame::ThinkingDelta {
        content_index,
        delta,
      } => {
        let block = replay.block(frame, *content_index)?;
        let Thinking(_, buffer) = block else {
          return Err(block.invalid(frame, *content_index, BlockKind::Thinking));
        };
        buffer.push_str(delta);
      }
      Frame::ToolCallDelta {
        content_index,
        delta,
      } => {
        let block = replay.block(frame, *content_index)?;
        let Call(_, json) = block else {
          return Err(block.invalid(frame, *content_index, BlockKind::ToolCall));
        };
        if !delta.is_empty() {
          json.get_or_insert_with(String::new).push_str(delta);
        }
      }
      Frame::ToolCallCheckpoint {
        content_index,
        json,
      } => {
        let block = replay.block(frame, *content_index)?;
        let Call(_, buffer) = block else {
          return Err(block.invalid(frame, *content_index, BlockKind::ToolCall));
        };
        buffer.get_or_insert_with(String::new).clone_from(json);
      }
      Frame::TextEnd {
        content_index,
        content,
        text_signature,
      } => {
        let block = replay.block(frame, *content_index)?;
        let Text(start, _) = block else {
          return Err(block.invalid(frame, *content_index, BlockKind::Text));
        };
        *block = Ended(AssistantContentBlock::Text(TextContent {
          text: Arc::from(content.as_str()),
          text_signature: text_signature.clone(),
          cache_breakpoint: start.cache_breakpoint,
        }));
      }
      Frame::ThinkingEnd {
        content_index,
        content,
        thinking_signature,
        redacted,
      } => {
        let block = replay.block(frame, *content_index)?;
        let Thinking(..) = block else {
          return Err(block.invalid(frame, *content_index, BlockKind::Thinking));
        };
        *block = Ended(AssistantContentBlock::Thinking(ThinkingContent {
          thinking: Arc::from(content.as_str()),
          thinking_signature: thinking_signature.clone(),
          redacted: *redacted,
        }));
      }
      Frame::ToolCallEnd {
        content_index,
        id,
        name,
        arguments,
        thought_signature,
        namespace,
      } => {
        let block = replay.block(frame, *content_index)?;
        let Call(..) = block else {
          return Err(block.invalid(frame, *content_index, BlockKind::ToolCall));
        };
        *block = Ended(AssistantContentBlock::ToolCall(ToolCall {
          id: id.clone(),
          name: name.clone(),
          arguments: arguments.clone(),
          thought_signature: thought_signature.clone(),
          namespace: namespace.clone(),
        }));
      }
    }
  }
  let mut message = partial.clone();
  message
    .content
    .extend(replay.blocks.into_iter().map(ReplayBlock::finish));
  Ok(Some(message))
}

#[cfg(test)]
mod tests;
