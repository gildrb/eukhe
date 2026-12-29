use std::collections::HashMap;

use eukhe_bend::rules::infer_guard::Guard;
use eukhe_chord::context::{AbortController, AbortSignal};
use eukhe_types::pi_ai::AssistantMessageEvent;

use super::stream_failure::{stream_repeating_failure, ProviderError};
use crate::types::ProviderRequestOptions;

pub const DEFAULT_STREAM_REPEAT_LIMIT: u32 = 64;

pub const MAX_CHUNK_BYTES: usize = 4096;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepetitionCut {
  pub chunks: u64,
  pub period: u32,
  pub line: String,
}

#[derive(Debug)]
pub struct RepetitionGuard {
  limit: u32,
  partial: HashMap<usize, String>,
  ids: HashMap<String, u64>,
  core: Guard,
}

impl RepetitionGuard {
  #[must_use]
  pub fn new(limit: u32) -> Self {
    Self {
      limit,
      partial: HashMap::new(),
      ids: HashMap::new(),
      core: Guard::new(limit),
    }
  }

  #[must_use]
  pub const fn limit(&self) -> u32 {
    self.limit
  }

  pub fn push(&mut self, content_index: usize, delta: &str) -> Option<RepetitionCut> {
    let mut rest = delta;
    loop {
      let partial = self.partial.entry(content_index).or_default();
      let room = MAX_CHUNK_BYTES.saturating_sub(partial.len());
      let (end, tail) = if let Some(end) = rest.find('\n').filter(|end| *end <= room) {
        (end, end + 1)
      } else if rest.len() > room {
        let end = (0..=room)
          .rev()
          .find(|&at| rest.is_char_boundary(at))
          .unwrap_or(0);
        (end, end)
      } else {
        partial.push_str(rest);
        return None;
      };
      partial.push_str(&rest[..end]);
      rest = &rest[tail..];
      let line = std::mem::take(partial);
      if line.trim().is_empty() {
        continue;
      }
      let seen = self.ids.get(&line).copied();
      let id = seen.unwrap_or_else(|| u64::try_from(self.ids.len()).unwrap_or(u64::MAX));
      if let Some(cut) = self.core.feed(id) {
        return Some(RepetitionCut {
          chunks: cut.chunks,
          period: cut.period,
          line,
        });
      }
      if seen.is_none() {
        self.ids.insert(line, id);
      }
    }
  }
}

#[derive(Debug)]
pub(crate) struct StreamRepeat {
  guard: RepetitionGuard,
  cut: AbortController,
  #[expect(dead_code, reason = "held only to keep the wrapped signal alive")]
  wrapped: Option<AbortSignal>,
}

impl StreamRepeat {
  pub(crate) fn arm<M>(request: &mut ProviderRequestOptions<M>) -> Self {
    let limit = request
      .stream_repeat_limit
      .filter(|limit| *limit > 0)
      .unwrap_or(DEFAULT_STREAM_REPEAT_LIMIT);
    let cut = AbortController::new();
    let wrapped = request.signal.take();
    request.signal = Some(wrapped.as_ref().map_or_else(
      || cut.signal(),
      |caller| AbortSignal::any(&[caller.clone(), cut.signal()]),
    ));
    Self {
      guard: RepetitionGuard::new(limit),
      cut,
      wrapped,
    }
  }

  pub(crate) fn watch(&mut self, event: &AssistantMessageEvent) -> Option<ProviderError> {
    let cut = if let AssistantMessageEvent::TextDelta {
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
      self.guard.push(*content_index, delta)?
    } else if let AssistantMessageEvent::Start { .. } = event {
      self.guard = RepetitionGuard::new(self.guard.limit());
      return None;
    } else {
      return None;
    };
    let limit = self.guard.limit();
    tracing::debug!(
      limit,
      chunks = cut.chunks,
      period = cut.period,
      "stream repetition guard cut the stream"
    );
    self.cut.abort(None);
    Some(ProviderError::StreamFailure(stream_repeating_failure(
      limit, cut.period, &cut.line,
    )))
  }
}

#[cfg(test)]
mod tests;
