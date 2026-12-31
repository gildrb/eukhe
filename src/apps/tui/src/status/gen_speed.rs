use std::fmt::Write;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use eukhe_types::ai::{AssistantMessage, StopReason, Usage};
use eukhe_types::pi_ai::{PromptProgress, ResponseTiming};
use tokio::task::JoinHandle;

const DECODE_RATE_AFTER: Duration = Duration::from_millis(250);

pub(crate) fn format_rate(tokens_per_second: f64) -> String {
  let mut text = String::with_capacity(8);
  push_rate(&mut text, tokens_per_second);
  text
}

fn push_rate(out: &mut String, tokens_per_second: f64) {
  let _ = if tokens_per_second >= 100.0 {
    write!(out, "{tokens_per_second:.0}")
  } else {
    write!(out, "{tokens_per_second:.1}")
  };
}

fn push_seconds(out: &mut String, span: Duration) {
  let seconds = span.as_secs_f64();
  let _ = if seconds < 1.0 {
    write!(out, "{seconds:.2}s")
  } else if seconds < 10.0 {
    write!(out, "{seconds:.1}s")
  } else {
    write!(out, "{seconds:.0}s")
  };
}

fn per_second(tokens: u64, span: Duration) -> Option<f64> {
  let seconds = span.as_secs_f64();
  if seconds > 0.0 {
    Some(tokens as f64 / seconds)
  } else {
    None
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct SpeedSample {
  pub(crate) uncached: u64,
  pub(crate) cache_read: u64,
  pub(crate) output: u64,
  pub(crate) ttft: Duration,
  pub(crate) decode: Duration,
}

impl SpeedSample {
  pub(crate) fn of(usage: &Usage, timing: &ResponseTiming) -> Option<Self> {
    let first = timing.first_token_ms?;
    let last = timing.last_token_ms.unwrap_or(first).max(first);
    Some(Self {
      uncached: usage.input.saturating_add(usage.cache_write),
      cache_read: usage.cache_read,
      output: usage.output,
      ttft: Duration::from_millis(first),
      decode: Duration::from_millis(last - first),
    })
  }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Prefill {
  Rate(f64),
  Cached,
  Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ResponseSpeed {
  pub ttft: Duration,
  pub prefill: Prefill,
  pub decode_tokens_per_second: Option<f64>,
}

impl ResponseSpeed {
  pub(crate) fn of(sample: SpeedSample) -> Self {
    let prompt = sample.uncached.saturating_add(sample.cache_read);
    let prefill = if prompt == 0 {
      Prefill::Unknown
    } else if sample.uncached.saturating_mul(20) <= prompt {
      Prefill::Cached
    } else {
      per_second(sample.uncached, sample.ttft).map_or(Prefill::Unknown, Prefill::Rate)
    };
    let decode_tokens_per_second = (sample.output >= 2)
      .then(|| per_second(sample.output - 1, sample.decode))
      .flatten();
    Self {
      ttft: sample.ttft,
      prefill,
      decode_tokens_per_second,
    }
  }

  pub(crate) fn summary(&self) -> String {
    let mut text = String::with_capacity(40);
    match self.prefill {
      Prefill::Rate(rate) => {
        text.push_str("prefill ");
        push_rate(&mut text, rate);
        text.push_str(" tok/s (TTFT ");
        push_seconds(&mut text, self.ttft);
        text.push(')');
      }
      Prefill::Cached => {
        text.push_str("prefill cached (TTFT ");
        push_seconds(&mut text, self.ttft);
        text.push(')');
      }
      Prefill::Unknown => {
        text.push_str("TTFT ");
        push_seconds(&mut text, self.ttft);
      }
    }
    if let Some(rate) = self.decode_tokens_per_second {
      text.push_str(crate::render::glyphs::SEP);
      text.push_str("decode ");
      push_rate(&mut text, rate);
      text.push_str(" tok/s");
    }
    text
  }
}

#[derive(Debug, Default)]
struct AddedPrompt {
  tokens: AtomicU64,
  pending: AtomicUsize,
}

#[derive(Debug, Clone)]
pub struct UncachedPrompt {
  last_output: u64,
  added: Arc<AddedPrompt>,
}

impl UncachedPrompt {
  #[must_use]
  pub fn tokens(&self) -> Option<u64> {
    (self.added.pending.load(Ordering::Acquire) == 0)
      .then(|| self.last_output + self.added.tokens.load(Ordering::Acquire))
  }
}

impl PartialEq for UncachedPrompt {
  fn eq(&self, other: &Self) -> bool {
    self.tokens() == other.tokens()
  }
}

#[derive(Debug, Clone, PartialEq)]
pub enum SpeedPhase {
  Prefill {
    since: Instant,
    progress: Option<PromptProgress>,
    uncached: Option<UncachedPrompt>,
  },
  Decode {
    since: Instant,
    first_token: Instant,
    tokens: u64,
  },
  Done(ResponseSpeed),
}

impl SpeedPhase {
  #[must_use]
  pub fn text(&self, now: Instant) -> String {
    match self {
      Self::Prefill {
        progress: Some(progress),
        ..
      } => format!("prefill {}/{} tokens", progress.processed, progress.total),
      Self::Prefill {
        since,
        progress: None,
        uncached,
      } => {
        let elapsed = now.saturating_duration_since(*since).as_secs_f64();
        let mut text = String::with_capacity(32);
        let _ = write!(text, "prefill {elapsed:.1}s");
        if let Some(tokens) = uncached.as_ref().and_then(UncachedPrompt::tokens) {
          let count = crate::status::status_line::format_count(tokens);
          let _ = write!(text, " ({count} tok)");
        }
        text
      }
      Self::Decode {
        first_token,
        tokens,
        ..
      } => {
        let elapsed = now.saturating_duration_since(*first_token);
        if let Some(rate) = (elapsed >= DECODE_RATE_AFTER)
          .then(|| per_second(tokens.saturating_sub(1), elapsed))
          .flatten()
        {
          let mut text = String::with_capacity(24);
          text.push_str("decode ");
          push_rate(&mut text, rate);
          text.push_str(" tok/s");
          text
        } else {
          "decode".to_string()
        }
      }
      Self::Done(speed) => speed.summary(),
    }
  }
}

#[derive(Debug, Default)]
pub(crate) struct SpeedClock {
  phase: Option<SpeedPhase>,
  added: Arc<AddedPrompt>,
  last_output: Option<u64>,
}

impl SpeedClock {
  pub(crate) fn phase(&self) -> Option<&SpeedPhase> {
    self.phase.as_ref()
  }

  pub(crate) fn request_started(&mut self, now: Instant) {
    self.phase = Some(SpeedPhase::Prefill {
      since: now,
      progress: None,
      uncached: self.last_output.map(|last_output| UncachedPrompt {
        last_output,
        added: Arc::clone(&self.added),
      }),
    });
  }

  pub(crate) fn prompt_added(
    &self,
    count: impl FnOnce() -> u64 + Send + 'static,
  ) -> Option<JoinHandle<()>> {
    self.last_output?;
    let added = Arc::clone(&self.added);
    added.pending.fetch_add(1, Ordering::AcqRel);
    Some(tokio::task::spawn_blocking(move || {
      added.tokens.fetch_add(count(), Ordering::AcqRel);
      added.pending.fetch_sub(1, Ordering::AcqRel);
    }))
  }

  pub(crate) fn prompt_progress(&mut self, update: PromptProgress) {
    if let Some(SpeedPhase::Prefill { progress, .. }) = &mut self.phase {
      *progress = Some(update);
    }
  }

  pub(crate) fn streamed(&mut self, now: Instant, tokens: u64) {
    match &mut self.phase {
      Some(SpeedPhase::Prefill { since, .. }) if tokens > 0 => {
        self.phase = Some(SpeedPhase::Decode {
          since: *since,
          first_token: now,
          tokens,
        });
      }
      Some(SpeedPhase::Decode {
        tokens: current, ..
      }) => *current = (*current).max(tokens),
      Some(SpeedPhase::Prefill { .. } | SpeedPhase::Done(_)) | None => {}
    }
  }

  pub(crate) fn settled(&mut self, message: &AssistantMessage, now: Instant) {
    self.added = Arc::default();
    self.last_output = Some(message.usage.output);
    let sample = match message.stop_reason {
      StopReason::Error | StopReason::Aborted => None,
      StopReason::Stop | StopReason::Length | StopReason::ToolUse => message
        .timing
        .as_ref()
        .and_then(|timing| SpeedSample::of(&message.usage, timing))
        .or_else(|| match self.phase {
          Some(SpeedPhase::Decode {
            since, first_token, ..
          }) => Some(SpeedSample {
            uncached: message
              .usage
              .input
              .saturating_add(message.usage.cache_write),
            cache_read: message.usage.cache_read,
            output: message.usage.output,
            ttft: first_token.saturating_duration_since(since),
            decode: now.saturating_duration_since(first_token),
          }),
          Some(SpeedPhase::Prefill { .. } | SpeedPhase::Done(_)) | None => None,
        }),
    };
    self.phase = sample.map(|sample| SpeedPhase::Done(ResponseSpeed::of(sample)));
  }
}

#[cfg(test)]
mod tests;
