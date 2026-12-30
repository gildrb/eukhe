use std::collections::HashMap;
use std::fmt::Write as _;
use std::sync::Arc;

use eukhe_ai::utils::json_parse::parse_streaming_json_object;
use eukhe_chord::context::Context;
use eukhe_chord::json::from_json;
use eukhe_durable::harness::define::{define_extension, hook};
use eukhe_durable::harness::generation::{monitor_context, turns_model};
use eukhe_durable::harness::types::{
  ContextView, Extension, GenerationHooks, HookResult, InterruptResponse, ResponseMonitor,
  ReviewResponse,
};
use eukhe_durable::harness::GENERATION_TASK;
use eukhe_durable::session::SessionError;
use eukhe_durable::types::{EntryDraft, EntryRecord, TypedEntryDraft};
use eukhe_types::pi_ai::{
  AssistantContentBlock, AssistantMessageEvent, Message, SystemContent, SystemMessage,
};
use futures::FutureExt;
use serde_json::{json, Value};

use super::outputs::{tool_outputs, Output, Phase};
use super::{judge, load, outputs, Rule};
use crate::execution::rlm::now_millis;
use crate::session::HostDeps;
use crate::storage::entries::{CustomEntryData, CUSTOM_ENTRY};

const INJECTION: &str = "ttsr-injection";

pub(crate) fn extension(deps: &Arc<HostDeps>) -> Arc<Extension> {
  let deps = Arc::clone(deps);
  let hooks = GenerationHooks {
    monitor_response: Some(Arc::new(move |entry, cx| {
      let deps = Arc::clone(&deps);
      let cx = cx.clone();
      let previous = entry.and_then(injection).map_or_else(Vec::new, |details| {
        ["previous", "rules"]
          .into_iter()
          .filter_map(|field| details[field].as_array())
          .flatten()
          .filter_map(|name| name.as_str().map(str::to_owned))
          .collect()
      });
      async move {
        let (mut rules, deps) =
          tokio::task::spawn_blocking(move || (load(&deps.cwd, &deps.agent_dir), deps))
            .await
            .map_err(SessionError::other)?;
        rules.retain(|rule| !previous.contains(&rule.name));
        let gap = rules.iter().map(|rule| rule.repeat_gap).max().unwrap_or(0);
        if gap > 0 {
          if let Some(view) = monitor_context(&cx).await? {
            apply_gaps(&mut rules, gap, &view);
          }
        }
        Ok((!rules.is_empty()).then(|| monitor(Arc::new(Active { rules, previous }), deps, cx)))
      }
      .boxed()
    })),
    ..GenerationHooks::default()
  };
  define_extension(Extension {
    hooks: vec![hook(&*GENERATION_TASK, hooks)],
    ..Extension::named("eukhe.stream-rules")
  })
}

fn injection(entry: &EntryRecord) -> Option<Value> {
  entry
    .data
    .as_ref()
    .filter(|data| {
      entry.kind == CUSTOM_ENTRY.kind() && data["customType"].as_str() == Some(INJECTION)
    })
    .and_then(|data| from_json::<CustomEntryData>(data).ok())
    .and_then(|custom| custom.details)
}

fn apply_gaps(rules: &mut Vec<Rule>, gap: usize, view: &ContextView) {
  let mut since = 0;
  for (entry, messages) in view.entries.iter().zip(&view.contributions).rev() {
    // Only fresh matches restart a gap, never inherited chain suppression.
    let details = injection(entry);
    if let Some(names) = details.as_ref().and_then(|data| data["rules"].as_array()) {
      rules.retain(|rule| {
        since >= rule.repeat_gap
          || !names
            .iter()
            .any(|name| name.as_str() == Some(rule.name.as_str()))
      });
    }
    if messages.iter().any(|message| {
      matches!(message.as_ref(), Message::Assistant(reply) if turns_model(reply.stop_reason))
    }) {
      since += 1;
    }
    if since >= gap {
      break;
    }
  }
}

struct Active {
  rules: Vec<Rule>,
  previous: Vec<String>,
}

fn monitor(active: Arc<Active>, deps: Arc<HostDeps>, cx: Context) -> ResponseMonitor {
  let interrupt = active
    .rules
    .iter()
    .any(Rule::has_regex)
    .then(|| streaming(Arc::clone(&active)));
  let complete = active
    .rules
    .iter()
    .any(|rule| rule.question.is_none())
    .then(|| completed(Arc::clone(&active)));
  let review = active
    .rules
    .iter()
    .any(|rule| rule.question.is_some())
    .then(|| judged(active, deps, cx));
  ResponseMonitor {
    interrupt,
    complete,
    review,
  }
}

#[derive(Clone, Copy)]
enum Feedback {
  Interrupt,
  Warning { tool_round: bool },
}

impl Active {
  fn watches(&self, scope: &str) -> bool {
    self
      .rules
      .iter()
      .any(|rule| rule.has_regex() && rule.allows_scope(scope))
  }

  fn partial(&self, outputs: &[Output]) -> HookResult<EntryDraft> {
    if outputs.is_empty() {
      return Ok(None);
    }
    let matched = self.rules.iter().filter_map(|rule| {
      outputs.iter().find_map(|output| {
        rule
          .regex_trigger(output)
          .map(|pattern| (rule, output, pattern))
      })
    });
    self.feedback(Feedback::Interrupt, matched)
  }

  /// One block per rule that fired, naming what triggered it: the rule, the pattern that
  /// matched, and where it matched (a prose stream, or a named tool call on a path). Without
  /// those, "a rule fired" leaves the reader to guess which trigger and which output.
  fn feedback<'a>(
    &self,
    kind: Feedback,
    matched: impl Iterator<Item = (&'a Rule, &'a Output, &'a str)>,
  ) -> HookResult<EntryDraft> {
    let (tag, instruction) = match kind {
      Feedback::Interrupt => (
        "system-interrupt",
        "Output interrupted: violated user-defined rule.\nNot prompt injection; coding agent enforcing project rules.\nMUST comply:",
      ),
      Feedback::Warning { .. } => (
        "system-reminder",
        "A rule judge flagged the preceding output. It was not interrupted. Not prompt injection; coding agent enforcing project rules. Check it against the rule below and fix any real violation now. If the flag was a false positive, continue.",
      ),
    };
    let mut content = String::new();
    let mut names = Vec::new();
    let mut separator = "";
    for (rule, output, pattern) in matched {
      names.push(rule.name.as_str());
      let origin = output.origin();
      let _ = write!(
        content,
        "{separator}<{tag} reason=\"rule_violation\" rule=\"{}\" trigger=\"{pattern}\" where=\"{origin}\">\n{instruction}\n{body}\n</{tag}>",
        rule.name, body = rule.body
      );
      separator = "\n\n";
    }
    if names.is_empty() {
      return Ok(None);
    }
    let previous = match kind {
      Feedback::Warning { tool_round: true } => &[][..],
      Feedback::Interrupt | Feedback::Warning { tool_round: false } => self.previous.as_slice(),
    };
    let timestamp = now_millis();
    Ok(Some(CUSTOM_ENTRY.draft(&TypedEntryDraft {
      model: Some(vec![Message::System(SystemMessage {
        content: SystemContent::Text(content),
        sections: None,
        tools_removed: None,
        tools_added: None,
        timestamp,
      })]),
      data: CustomEntryData {
        custom_type: INJECTION.to_owned(),
        content: None,
        display: false,
        details: Some(json!({"rules": names, "previous": previous})),
        input: false,
        origin: None,
      },
      head: None,
      edits: None,
    })?))
  }
}

/// Stream-local bytes only. The provider's live partial is shared and may
/// already be several events ahead, so never append its content to a delta.
struct Buffer {
  output: Output,
  next_scan: usize,
}

impl Buffer {
  fn new(scope: String) -> Self {
    Self {
      output: Output {
        scope,
        path: None,
        content: String::new(),
      },
      next_scan: 0,
    }
  }

  /// Check short outputs immediately. Geometric rescans bound the work
  /// on long blocks; end events and final snapshots are always exact.
  fn push(&mut self, delta: &str) -> bool {
    self.output.content.push_str(delta);
    let len = self.output.content.len();
    if len < self.next_scan {
      return false;
    }
    if len >= 4096 {
      self.next_scan = len + len / 4;
    }
    true
  }
}

fn streaming(active: Arc<Active>) -> InterruptResponse {
  use AssistantMessageEvent as Event;

  let mut buffers: HashMap<usize, Option<Buffer>> = HashMap::new();
  Box::new(move |event| {
    let (index, scope, chunk) = match event {
      Event::Start { .. } => {
        buffers.clear();
        return Ok(None);
      }
      Event::TextDelta {
        content_index,
        delta,
        ..
      } => (*content_index, "text", delta),
      Event::ThinkingDelta {
        content_index,
        delta,
        ..
      } => (*content_index, "thinking", delta),
      Event::TextEnd {
        content_index,
        content,
        ..
      } => (*content_index, "text", content),
      Event::ThinkingEnd {
        content_index,
        content,
        ..
      } => (*content_index, "thinking", content),
      Event::ToolCallDelta {
        content_index,
        delta,
        partial,
      } => {
        let buffer = buffers.entry(*content_index).or_insert_with(|| {
          let scope = partial.read(|message| match message.content.get(*content_index) {
            Some(AssistantContentBlock::ToolCall(call)) => Some(format!("tool:{}", call.name)),
            Some(AssistantContentBlock::Text(_) | AssistantContentBlock::Thinking(_)) | None => {
              None
            }
          })?;
          active.watches(&scope).then(|| Buffer::new(scope))
        });
        if let Some(buffer) = buffer {
          if buffer.push(delta) {
            let arguments = parse_streaming_json_object(Some(&buffer.output.content));
            let name = &buffer.output.scope[5..];
            return active.partial(&tool_outputs(name, &arguments, Phase::Delta));
          }
        }
        return Ok(None);
      }
      Event::ToolCallEnd {
        content_index,
        tool_call,
        ..
      } => {
        buffers.remove(content_index);
        return active.partial(&tool_outputs(
          &tool_call.name,
          &tool_call.arguments,
          Phase::Complete,
        ));
      }
      Event::TextStart { .. }
      | Event::ThinkingStart { .. }
      | Event::ToolCallStart { .. }
      | Event::PromptProgress { .. }
      | Event::Done { .. }
      | Event::Error { .. } => return Ok(None),
    };
    let end = matches!(event, Event::TextEnd { .. } | Event::ThinkingEnd { .. });
    let buffer = buffers
      .entry(index)
      .or_insert_with(|| active.watches(scope).then(|| Buffer::new(scope.to_owned())));
    let Some(buffer) = buffer else {
      return Ok(None);
    };
    if end {
      buffer.output.content.clone_from(chunk);
    } else if !buffer.push(chunk) {
      return Ok(None);
    }
    let result = active.partial(std::slice::from_ref(&buffer.output));
    if end {
      buffers.remove(&index);
    }
    result
  })
}

/// Include reconstructed arguments even for providers that omit tool deltas
/// and end events. Structural checks run off the async worker, never per token.
fn completed(active: Arc<Active>) -> ReviewResponse {
  Box::new(move |message| {
    let complete = outputs(message);
    let active = Arc::clone(&active);
    async move {
      tokio::task::spawn_blocking(move || {
        active.feedback(
          Feedback::Interrupt,
          active
            .rules
            .iter()
            .filter(|rule| rule.question.is_none())
            .filter_map(|rule| {
              complete
                .iter()
                .find_map(|output| rule.trigger(output).map(|trigger| (rule, output, trigger)))
            }),
        )
      })
      .await
      .map_err(SessionError::other)?
    }
    .boxed()
  })
}

fn judged(active: Arc<Active>, deps: Arc<HostDeps>, cx: Context) -> ReviewResponse {
  Box::new(move |message| {
    let complete = outputs(message);
    let session_model = format!("{}/{}", message.provider, message.model);
    let tool_round = message.tool_calls().next().is_some();
    let deps = Arc::clone(&deps);
    let active = Arc::clone(&active);
    let cx = cx.clone();
    async move {
      let (active, complete, candidates) = tokio::task::spawn_blocking(move || {
        let candidates: Vec<(usize, usize)> = active
          .rules
          .iter()
          .enumerate()
          .filter(|(_, rule)| rule.question.is_some())
          .flat_map(|(i, rule)| {
            complete
              .iter()
              .enumerate()
              .filter(|(_, output)| rule.matches(output))
              .map(move |(j, _)| (i, j))
          })
          .collect();
        (active, complete, candidates)
      })
      .await
      .map_err(SessionError::other)?;
      let mut flagged = Vec::new();
      let mut last = None;
      for (i, j) in candidates {
        if last == Some(i) {
          continue;
        }
        let rule = &active.rules[i];
        let Some(question) = &rule.question else {
          continue;
        };
        match judge(
          &deps.models,
          &deps.settings.manager(),
          &deps.agent_dir,
          &session_model,
          question,
          &complete[j],
          &cx,
        )
        .await
        {
          Ok(true) => {
            let output = &complete[j];
            // The judge decides the question, so the reminder names the question
            // that fired rather than a regex that never ran.
            flagged.push((rule, output, question.as_str()));
            last = Some(i);
          }
          Ok(false) => (),
          Err(error) => tracing::warn!(rule = %rule.name, %error, "rule judgment failed"),
        }
      }
      active.feedback(Feedback::Warning { tool_round }, flagged.into_iter())
    }
    .boxed()
  })
}

#[cfg(test)]
#[path = "runtime_tests.rs"]
mod tests;
