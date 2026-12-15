//! A monitor belongs to one generation attempt. Its corrective chain is
//! suppressed unconditionally; repeat gaps use the committed request history.
//! Side requests (rule generation, judgments, summaries) never enter this hook.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::sync::Arc;

use eukhe_ai::utils::json_parse::parse_streaming_json_object;
use eukhe_chord::context::Context;
use eukhe_chord::json::from_json;
use eukhe_durable::harness::define::{define_extension, hook};
use eukhe_durable::harness::generation::monitor_context;
use eukhe_durable::harness::types::{
    ContextView, Extension, GenerationHooks, HookResult, InterruptResponse, ResponseMonitor,
    ReviewResponse,
};
use eukhe_durable::harness::GENERATION_TASK;
use eukhe_durable::session::SessionError;
use eukhe_durable::types::{EntryDraft, EntryRecord};
use eukhe_types::pi_ai::{AssistantContentBlock, AssistantMessageEvent, Message, UserContent};
use futures::FutureExt;
use serde_json::{json, Value};

use super::outputs::{tool_outputs, Output};
use super::{judge, load, outputs, Rule};
use crate::durable::entries::{custom_entry_draft, CustomEntryData, CUSTOM_ENTRY};
use crate::durable::rlm::now_millis;
use crate::durable::HostDeps;

const INJECTION: &str = "ttsr-injection";

pub(in crate::durable) fn extension(deps: &Arc<HostDeps>) -> Arc<Extension> {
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
                Ok((!rules.is_empty())
                    .then(|| monitor(Arc::new(Active { rules, previous }), deps, cx)))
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
        since += messages
            .iter()
            .filter(|message| !matches!(message.as_ref(), Message::System(_)))
            .count();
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
    Warning,
}

impl Active {
    fn watches(&self, scope: &str) -> bool {
        self.rules
            .iter()
            .any(|rule| rule.has_regex() && rule.allows_scope(scope))
    }

    fn partial(&self, outputs: &[Output]) -> HookResult<EntryDraft> {
        let matched = self.rules.iter().filter_map(|rule| {
            outputs
                .iter()
                .find(|output| rule.matches_regex(output))
                .and_then(|output| {
                    rule.regex_hit(&output.content)
                        .map(|pattern| (rule, outputs.first().expect("an output"), pattern))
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
        let matched: Vec<_> = matched.collect();
        if matched.is_empty() {
            return Ok(None);
        }
        let (tag, instruction) = match kind {
            Feedback::Interrupt => ("system-interrupt", "Output interrupted: violated a user-defined rule. Retry the response and comply with the rule below."),
            Feedback::Warning => ("system-reminder", "A rule judge flagged the preceding output. It was not interrupted. Check it against the rule below and fix any real violation now. If the flag was a false positive, continue."),
        };
        let names: Vec<String> = matched
            .iter()
            .map(|(rule, _, _)| rule.name.clone())
            .collect();
        let content = matched
            .iter()
            .map(|(rule, output, pattern)| {
                let origin = output.origin();
                let mut block = String::new();
                let _ = write!(
                    block,
                    "<{tag} reason=\"rule_violation\" rule=\"{}\" trigger=\"{pattern}\" where=\"{origin}\">\n{instruction}\n\n{body}\n</{tag}>",
                    rule.name, body = rule.body
                );
                block
            })
            .collect::<Vec<_>>()
            .join("\n\n");
        Ok(Some(custom_entry_draft(
            INJECTION,
            UserContent::Text(content),
            /*display*/ false,
            Some(json!({"rules": names, "previous": self.previous})),
            now_millis(),
        )?))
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
                    let scope =
                        partial.read(|message| match message.content.get(*content_index) {
                            Some(AssistantContentBlock::ToolCall(call)) => {
                                Some(format!("tool:{}", call.name))
                            }
                            Some(
                                AssistantContentBlock::Text(_) | AssistantContentBlock::Thinking(_),
                            )
                            | None => None,
                        })?;
                    active.watches(&scope).then(|| Buffer::new(scope))
                });
                if let Some(buffer) = buffer {
                    if buffer.push(delta) {
                        let arguments = parse_streaming_json_object(Some(&buffer.output.content));
                        return active
                            .partial(&tool_outputs(&buffer.output.scope[5..], &arguments));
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
                return active.partial(&tool_outputs(&tool_call.name, &tool_call.arguments));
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
                            let output = complete.iter().find(|output| rule.matches(output))?;
                            // A judge-less rule fires on its triggers or on structural patterns; a
                            // structural match has no regex to name, so the origin carries the weight.
                            Some((rule, output, rule.regex_hit(&output.content).unwrap_or("*")))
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
            active.feedback(Feedback::Warning, flagged.into_iter())
        }
        .boxed()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use eukhe_ai::providers::faux::{
        faux_assistant_message, faux_tool_call, FauxAssistantMessageOptions,
    };
    use eukhe_types::pi_ai::{AssistantMessageEvent as Event, JsonObject, Partial};

    fn active(scope: &str) -> Arc<Active> {
        let rule = Rule::parse(&json!({
            "name": "avoid", "description": "Avoid unsafe casts", "body": "Narrow the type first.",
            "scope": scope, "condition": "as any"
        }).to_string()).unwrap();
        Arc::new(Active {
            rules: vec![rule],
            previous: Vec::new(),
        })
    }

    #[test]
    fn failover_resets_prose_and_thinking_is_independent() {
        let mut check = streaming(active("thinking"));
        let partial = Partial::new(faux_assistant_message(
            "",
            FauxAssistantMessageOptions::default(),
        ));
        let thinking = |delta: &str| Event::ThinkingDelta {
            content_index: 0,
            delta: delta.to_owned(),
            partial: partial.clone(),
        };
        assert!(check(&thinking("as ")).unwrap().is_none());
        assert!(check(&Event::Start {
            partial: partial.clone()
        })
        .unwrap()
        .is_none());
        assert!(check(&thinking("any")).unwrap().is_none());
        assert!(check(&Event::TextDelta {
            content_index: 1,
            delta: "as any".to_owned(),
            partial: partial.clone(),
        })
        .unwrap()
        .is_none());
        assert!(check(&thinking(" as ")).unwrap().is_none());
        assert!(check(&thinking("any")).unwrap().is_some());
    }

    #[test]
    fn interleaved_calls_match_only_their_own_paths_and_payloads() {
        let mut check = streaming(active("tool:write(*.ts)"));
        let partial = Partial::new(faux_assistant_message(
            vec![
                faux_tool_call("write", JsonObject::new(), Some("a".to_owned())),
                faux_tool_call("write", JsonObject::new(), Some("b".to_owned())),
            ],
            FauxAssistantMessageOptions::default(),
        ));
        let mut send = |content_index, delta: &str| {
            check(&Event::ToolCallDelta {
                content_index,
                delta: delta.to_owned(),
                partial: partial.clone(),
            })
            .unwrap()
        };
        assert!(send(0, r#"{"path":"app.ts","content":"value as "#).is_none());
        assert!(send(1, r#"{"path":"notes.md","content":"value as any"}"#).is_none());
        assert!(send(0, r#"any"}"#).is_some());
    }

    #[tokio::test]
    async fn final_only_calls_are_checked_but_question_prefilters_do_not_interrupt() {
        let message = faux_assistant_message(
            faux_tool_call(
                "write",
                JsonObject::from_iter([
                    ("path".to_owned(), json!("main.ts")),
                    ("content".to_owned(), json!("return value as any;")),
                ]),
                Some("call".to_owned()),
            ),
            FauxAssistantMessageOptions::default(),
        );
        let mut rules = active("tool:write(*.ts)");
        assert!(completed(Arc::clone(&rules))(&message)
            .await
            .unwrap()
            .is_some());
        Arc::get_mut(&mut rules).unwrap().rules[0].question =
            Some("Does it bypass type checking?".to_owned());
        assert!(completed(rules)(&message).await.unwrap().is_none());
    }

    /// The text a draft injects: the user message it feeds the next attempt.
    fn injected_text(draft: &EntryDraft) -> String {
        let messages = draft
            .model
            .as_ref()
            .expect("an injection feeds the next attempt");
        let [eukhe_types::pi_ai::Message::User(user)] = messages.as_slice() else {
            panic!("an injection is one user message, got {}", messages.len());
        };
        match &user.content {
            UserContent::Text(text) => text.clone(),
            UserContent::Blocks(blocks) => blocks
                .iter()
                .map(|block| match block {
                    eukhe_types::pi_ai::UserContentBlock::Text(text) => text.text.clone(),
                    eukhe_types::pi_ai::UserContentBlock::Image(_) => {
                        panic!("an injection carries no image")
                    }
                })
                .collect::<Vec<_>>()
                .join(""),
        }
    }

    /// The injected entry is the only trace a run leaves of why it stopped, so it names the
    /// rule, the trigger that fired and the output it fired on.
    #[test]
    fn an_interruption_names_the_rule_trigger_and_output() {
        let draft = active("tool:write(*.ts)")
            .partial(&[Output {
                scope: "tool:write".to_owned(),
                path: Some("src/app.ts".to_owned()),
                content: "return value as any;".to_owned(),
            }])
            .unwrap()
            .expect("an interruption");
        let text = injected_text(&draft);
        assert!(text.contains(r#"rule="avoid""#), "{text}");
        assert!(text.contains(r#"trigger="as any""#), "{text}");
        assert!(
            text.contains(r#"where="tool:write on src/app.ts""#),
            "{text}"
        );
        assert!(
            text.ends_with("Narrow the type first.\n</system-interrupt>"),
            "{text}"
        );
    }

    /// A prose interruption has no path, so it names the stream instead.
    #[test]
    fn a_prose_interruption_names_the_stream() {
        let draft = active("text")
            .partial(&[Output {
                scope: "text".to_owned(),
                path: None,
                content: "cast it as any here".to_owned(),
            }])
            .unwrap()
            .expect("an interruption");
        let text = injected_text(&draft);
        assert!(text.contains(r#"trigger="as any""#), "{text}");
        assert!(text.contains(r#"where="text""#), "{text}");
    }
}
