mod detect;

#[cfg(test)]
mod corpus_tests;
#[cfg(test)]
mod tests;

use std::sync::{Arc, Mutex, MutexGuard};

use eukhe_types::pi_ai::{
  AssistantContentBlock, AssistantMessage, AssistantMessageEvent, Message, SystemContent,
  UserContent, UserContentBlock,
};
use futures::{FutureExt as _, StreamExt as _};
use sha2::{Digest, Sha256};

use crate::utils::event_stream::AssistantMessageEventStream;
use detect::{is_word, Ips};
use eukhe_bend::rules::privacy::{Class, Token, Tokens};

/// Whether the model's endpoint leaves the machine: loopback hosts
/// (`localhost`, `127.0.0.0/8`, `::1`) are local, everything else is
/// remote.
#[must_use]
pub fn is_local(base_url: &str) -> bool {
  let rest = base_url
    .split_once("://")
    .map_or(base_url, |(_, rest)| rest);
  let authority = rest.split(['/', '?', '#']).next().unwrap_or(rest);
  let host = authority
    .rsplit_once('@')
    .map_or(authority, |(_, host)| host);
  // A bracketed IPv6 keeps its brackets through the port strip.
  let host = if let Some(inner) = host.strip_prefix('[') {
    inner.split(']').next().unwrap_or(inner)
  } else {
    host.split(':').next().unwrap_or(host)
  };
  let host = host.to_ascii_lowercase();
  host == "localhost" || host.starts_with("127.") || host == "::1"
}

/// The one-way token of a credential `value` in `class`: `CLASS_<6 hex>`.
fn pseudonym(class: Class, value: &str) -> String {
  let digest = Sha256::digest(value.as_bytes());
  format!(
    "{}_{:02x}{:02x}{:02x}",
    class.name(),
    digest[0],
    digest[1],
    digest[2]
  )
}

// The token scan
// --------------

/// One left-to-right pass over `text`: at each position whose preceding
/// char is no word char, `detect` names a value — its start, its end and
/// its payload — and the pass collects every value in order. A value ends
/// in a word char, so the scan resumes after it, never inside it.
fn scan_values<P>(
  text: &str,
  mut detect: impl FnMut(usize) -> Option<(usize, usize, P)>,
) -> Vec<(usize, usize, P)> {
  let mut found = Vec::new();
  let mut at = 0;
  let mut after_word = false;
  while let Some(c) = text[at..].chars().next() {
    if !after_word {
      if let Some((start, end, payload)) = detect(at) {
        found.push((start, end, payload));
        at = end;
        // A token ends in a word char.
        after_word = true;
        continue;
      }
    }
    after_word = is_word(c);
    at += c.len_utf8();
  }
  found
}

// The map of the mapped classes
// -----------------------------

/// The token map of one session, kept in the compiled core: it opens
/// empty, is append-only, has one index space per class (from 1) and is
/// stable for the session's life. Clones share the map: the session holds
/// it, and each request's scrub and its answer's restore (on whatever
/// thread the answer arrives) take a clone; it is dropped with the last.
#[derive(Clone, Default)]
pub struct TokenMap {
  tokens: Arc<Mutex<Tokens>>,
}

impl TokenMap {
  fn lock(&self) -> MutexGuard<'_, Tokens> {
    self
      .tokens
      .lock()
      .unwrap_or_else(std::sync::PoisonError::into_inner)
  }
}

// The scrubber
// ------------

/// Scrubs one request's text: every detected value becomes its class's
/// token (`detect.rs`), numbered in the session's map.
#[derive(Clone)]
pub struct Scrubber {
  /// The phrases of `privacy.terms`, longest first.
  terms: Vec<Vec<char>>,
  /// The map of the session the request belongs to.
  tokens: TokenMap,
}

impl Scrubber {
  /// The scrubber for `terms` (`privacy.terms`) of the session whose map
  /// is `tokens`: every phrase becomes a `PERSON_<n>` token at word
  /// boundaries, case-insensitively.
  #[must_use]
  pub fn new(terms: &[String], tokens: TokenMap) -> Self {
    let mut terms: Vec<Vec<char>> = terms
      .iter()
      .filter(|term| !term.trim().is_empty())
      .map(|term| term.chars().collect())
      .collect();
    terms.sort_by_key(|term| std::cmp::Reverse(term.len()));
    terms.dedup();
    Self { terms, tokens }
  }

  /// The map of the session this scrubber numbers values in.
  #[must_use]
  pub fn tokens(&self) -> &TokenMap {
    &self.tokens
  }

  /// Scrub one string in one left-to-right pass: at each position whose
  /// char before (in the output) is no word char, the first class whose
  /// grammar matches replaces the value with its token. One call to the
  /// core decides the string's IP addresses, one step asks the tokens
  /// of its values. A string with nothing to scrub is returned borrowed.
  #[must_use]
  pub fn scrub_cow<'a>(&self, input: &'a str) -> std::borrow::Cow<'a, str> {
    let mut tokens = self.tokens.lock();
    let ips = Ips::of(input);
    // Each value: where it starts, where it ends, its class.
    let found = scan_values(input, |at| {
      detect::detect(input, at, &self.terms, &ips, tokens.mapped())
        .map(|value| (at + value.keep, value.end, value.class))
    });
    if found.is_empty() {
      return std::borrow::Cow::Borrowed(input);
    }
    let values: Vec<(Class, &str)> = found
      .iter()
      .map(|&(start, end, class)| (class, &input[start..end]))
      .collect();
    // A value longer than the wire carries (never a real one) goes one
    // way: nothing of it leaves in clear.
    let asked = tokens
      .scrub(&values)
      .unwrap_or_else(|_| vec![Token::OneWay; values.len()]);
    let mut out = String::with_capacity(input.len());
    let mut copied = 0;
    for (&(start, end, class), token) in found.iter().zip(asked) {
      out.push_str(&input[copied..start]);
      if let Token::Mapped(index) = token {
        out.push_str(class.name());
        out.push('_');
        out.push_str(&index.to_string());
      } else {
        out.push_str(&pseudonym(class, &input[start..end]));
      }
      copied = end;
    }
    out.push_str(&input[copied..]);
    std::borrow::Cow::Owned(out)
  }

  /// Scrub one string, always owned.
  #[must_use]
  pub fn scrub_str(&self, input: &str) -> String {
    self.scrub_cow(input).into_owned()
  }

  /// Scrub one string in place: strings with nothing to scrub keep the
  /// already-owned text, so the borrowed scrub rewrites only changed text.
  fn scrub_in_place(&self, text: &mut String) {
    if let std::borrow::Cow::Owned(scrubbed) = self.scrub_cow(text) {
      *text = scrubbed;
    }
  }

  fn scrub_arc_in_place(&self, text: &mut Arc<str>) {
    if let std::borrow::Cow::Owned(scrubbed) = self.scrub_cow(text) {
      *text = Arc::from(scrubbed);
    }
  }

  /// Scrub the text of every text block; images stay as they are.
  fn scrub_text_blocks(&self, blocks: &mut [UserContentBlock]) {
    for block in blocks {
      if let UserContentBlock::Text(text) = block {
        self.scrub_arc_in_place(&mut text.text);
      }
    }
  }

  /// Scrub the text fields of one request's messages. Images are
  /// untouched; tool call arguments are scrubbed per string value.
  /// Every message is cloned once into the owned result; text that
  /// survives unchanged keeps its clone's copy untouched.
  #[must_use]
  pub fn scrub_messages_ref(&self, messages: &[Message]) -> Vec<Message> {
    messages
      .iter()
      .map(|message| match message {
        Message::System(system) => {
          let mut system = system.clone();
          if let SystemContent::Text(text) = &mut system.content {
            self.scrub_in_place(text);
          } else if let SystemContent::Blocks(blocks) = &mut system.content {
            for block in blocks {
              self.scrub_arc_in_place(&mut block.text);
            }
          }
          Message::System(system)
        }
        Message::User(user) => {
          let mut user = user.clone();
          if let UserContent::Text(text) = &mut user.content {
            self.scrub_in_place(text);
          } else if let UserContent::Blocks(blocks) = &mut user.content {
            self.scrub_text_blocks(blocks);
          }
          Message::User(user)
        }
        Message::Assistant(assistant) => {
          let mut assistant = assistant.clone();
          for block in &mut assistant.content {
            match block {
              AssistantContentBlock::Text(text) => {
                self.scrub_arc_in_place(&mut text.text);
              }
              AssistantContentBlock::Thinking(thinking) => {
                self.scrub_arc_in_place(&mut thinking.thinking);
              }
              AssistantContentBlock::ToolCall(call) => {
                call.arguments = call
                  .arguments
                  .iter()
                  .map(|(key, value)| (key.clone(), self.scrub_json(value)))
                  .collect();
              }
            }
          }
          Message::Assistant(assistant)
        }
        Message::ToolResult(result) => {
          let mut result = result.clone();
          self.scrub_text_blocks(&mut result.content);
          result.details = result
            .details
            .as_ref()
            .map(|details| self.scrub_json(details));
          Message::ToolResult(result)
        }
      })
      .collect()
  }

  /// Scrub every string in a JSON tree (keys stay), read-only: strings
  /// with nothing to scrub keep their clone's copy untouched.
  #[must_use]
  pub fn scrub_json(&self, value: &serde_json::Value) -> serde_json::Value {
    if let serde_json::Value::String(text) = value {
      serde_json::Value::String(self.scrub_cow(text).into_owned())
    } else if let serde_json::Value::Array(items) = value {
      serde_json::Value::Array(items.iter().map(|item| self.scrub_json(item)).collect())
    } else if let serde_json::Value::Object(map) = value {
      serde_json::Value::Object(
        map
          .iter()
          .map(|(key, value)| (key.clone(), self.scrub_json(value)))
          .collect(),
      )
    } else {
      value.clone()
    }
  }

  /// Scrub the text fields of one request's messages, by value: the
  /// owned copy the wire needs is built once, by the borrowed scrub.
  /// Kept for the out-of-scope caller `eukhe-durable` `harness::generation`.
  #[allow(clippy::needless_pass_by_value)]
  #[must_use]
  pub fn scrub_messages(&self, messages: Vec<Message>) -> Vec<Message> {
    self.scrub_messages_ref(&messages)
  }
}

// The restore
// -----------

impl TokenMap {
  /// Map every mapped token of `text` back to its value in this
  /// session's map: the inverse of [`Scrubber::scrub_str`] on every
  /// reversible class. A token is read where the scrub writes one (no
  /// word char before or after); a token the map does not hold (one
  /// this session never issued), and every one-way token, stays as it
  /// is. One step asks the core the values of the text's tokens.
  #[must_use]
  pub fn restore(&self, text: &str) -> String {
    if !text.contains('_') {
      return text.to_owned();
    }
    let mut tokens = self.lock();
    // Each token: where it starts, where it ends, its class and index.
    let found = scan_values(text, |at| {
      detect::token_at(text, at, tokens.mapped()).and_then(|(class, end)| {
        let index = text[at + class.name().len() + 1..end].parse::<u32>().ok()?;
        Some((at, end, (class, index)))
      })
    });
    if found.is_empty() {
      return text.to_owned();
    }
    let asked: Vec<(Class, u32)> = found
      .iter()
      .map(|&(_, _, (class, index))| (class, index))
      .collect();
    let values = tokens.restore(&asked);
    let mut out = String::with_capacity(text.len());
    let mut copied = 0;
    for ((start, end, _), value) in found.into_iter().zip(values) {
      if let Some(value) = value {
        out.push_str(&text[copied..start]);
        out.push_str(&value);
        copied = end;
      }
    }
    out.push_str(&text[copied..]);
    out
  }

  /// [`Self::restore`] every string in a JSON tree (keys stay).
  #[must_use]
  pub fn restore_json(&self, value: serde_json::Value) -> serde_json::Value {
    match value {
      serde_json::Value::String(text) => serde_json::Value::String(self.restore(&text)),
      serde_json::Value::Array(items) => serde_json::Value::Array(
        items
          .into_iter()
          .map(|item| self.restore_json(item))
          .collect(),
      ),
      serde_json::Value::Object(map) => serde_json::Value::Object(
        map
          .into_iter()
          .map(|(key, value)| (key, self.restore_json(value)))
          .collect(),
      ),
      other => other,
    }
  }

  /// The model's answer to a scrubbed request of this session with every
  /// mapped token restored: its text, its thinking and its tool calls'
  /// arguments, so a tool runs against the real strings and the
  /// transcript keeps them.
  #[must_use]
  pub fn restore_message(&self, mut message: AssistantMessage) -> AssistantMessage {
    for block in &mut message.content {
      match block {
        AssistantContentBlock::Text(text) => text.text = self.restore(&text.text).into(),
        AssistantContentBlock::Thinking(thinking) => {
          thinking.thinking = self.restore(&thinking.thinking).into();
        }
        AssistantContentBlock::ToolCall(call) => {
          call.arguments = std::mem::take(&mut call.arguments)
            .into_iter()
            .map(|(key, value)| (key, self.restore_json(value)))
            .collect();
        }
      }
    }
    message
  }

  /// The stream of a scrubbed request of this session as its reader sees
  /// it: every event of `source` in order, the terminal message (`done`,
  /// `error`) restored ([`Self::restore_message`]) with this session's
  /// map, whatever thread the task runs on. The live partial and its
  /// deltas stay as the model wrote them; the terminal message is the one
  /// the transcript keeps and the tools run. Must be called inside a
  /// tokio runtime.
  #[must_use]
  pub fn restore_stream(&self, source: AssistantMessageEventStream) -> AssistantMessageEventStream {
    let out = AssistantMessageEventStream::new();
    let target = out.downgrade();
    let map = self.clone();
    tokio::spawn(async move {
      let forward = async {
        let mut events = source.events();
        while let Some(event) = events.next().await {
          target.push(match event {
            AssistantMessageEvent::Done { reason, message } => AssistantMessageEvent::Done {
              reason,
              message: map.restore_message(message),
            },
            AssistantMessageEvent::Error { reason, error } => AssistantMessageEvent::Error {
              reason,
              error: map.restore_message(error),
            },
            other @ (AssistantMessageEvent::Start { .. }
            | AssistantMessageEvent::PromptProgress { .. }
            | AssistantMessageEvent::TextStart { .. }
            | AssistantMessageEvent::TextDelta { .. }
            | AssistantMessageEvent::TextEnd { .. }
            | AssistantMessageEvent::ThinkingStart { .. }
            | AssistantMessageEvent::ThinkingDelta { .. }
            | AssistantMessageEvent::ThinkingEnd { .. }
            | AssistantMessageEvent::ToolCallStart { .. }
            | AssistantMessageEvent::ToolCallDelta { .. }
            | AssistantMessageEvent::ToolCallEnd { .. }) => other,
          });
        }
        target.end(
          source
            .result()
            .now_or_never()
            .map(|message| map.restore_message(message)),
        );
      };
      tokio::select! {
        biased;
        () = target.closed() => {},
        () = forward => {},
      }
    });
    out
  }
}
