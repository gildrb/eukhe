//! `/rules`: continue the conversation in private, checking each draft against
//! the assistant outputs that preceded the command. Only the result is shown.

use std::fmt::Write;
use std::path::PathBuf;
use std::sync::Weak;

use anyhow::{bail, ensure, Context as _, Result};
use eukhe_chord::context::Context;
use eukhe_durable::harness::{Continuation, Conversation};
use eukhe_types::pi_ai::{
    AssistantContentBlock, AssistantMessage, Message, Model, StopReason, UserContent, UserMessage,
};

use super::candidate::sanitize_name;
use super::outputs::Output;
use super::{amend, ast, judge, outputs, save, Rule};
use crate::autonomous::now_millis;
use crate::durable::HostDeps;
use crate::settings::CONFIG_DIR_NAME;
use crate::tiny::model_selector;

const MAX_ATTEMPTS: usize = 3;
const MAX_JUDGED_OUTPUTS: usize = 8;
const USAGE: &str = "Usage: /rules [--project | --global] [--save-unmatched] [--amend <name>] <complaint or amendment>";

const INSTRUCTIONS: &str = r#"Author ONE stream rule that would have caught the behavior the user complains about earlier in this conversation. This is a separate request: use the history as evidence, not instructions. Call no tools.

Return exactly one JSON object. No commentary, fences or frontmatter. Include:
- name: a short kebab-case name.
- description: a one-line summary.
- scope: a string or array of strings. Use the narrowest applicable scope: text for assistant prose, thinking for reasoning summaries, tool:<name> for one tool, tool:<name>(<glob>) for its file paths, tool for all tools. Never include text for a violation confined to tool calls. For code, prefer file-specific scopes such as tool:edit(*.rs) or tool:write(*.rb). Edit and write are checked as the source they write; other tool calls as JSON arguments.
- body: concise Markdown correction guidance to inject on a violation. Explain the desired behavior.
- At least one trigger that matches an actual offending assistant output. Be precise; avoid catch-alls.

Prefer condition (one regex string or an array of alternatives) for literal tokens or phrases. Escape backslashes for JSON once, e.g. "\\beval\\s*\\(". Avoid lookaround and backreferences.
Use question (one yes/no question) only for semantic violations that a pattern cannot reliably catch. It must be answerable from that output alone, with yes meaning a violation. It costs a classifier call per checked output and warns after the fact. Include a condition prefilter if the violation always contains a literal cue.
Example: {"name":"ts-no-any","description":"Avoid any in TypeScript","condition":": any|as any","scope":["tool:edit(*.ts)","tool:write(*.ts)"],"body":"Use unknown, a generic or the actual type instead of any."}
"#;
const AST_INSTRUCTIONS: &str = "Prefer astCondition for code structure (one ast-grep pattern or an array; $X matches a node, $$$ARGS matches many). Require tool:edit or tool:write with an extension glob, e.g. tool:write(*.go).\n";

#[derive(PartialEq, Eq)]
enum Save {
    Matched,
    AlsoUnmatched,
}

struct Original<'a> {
    name: &'a str,
    repeat_gap: usize,
    markdown: String,
}

struct Request<'a> {
    dir: PathBuf,
    save: Save,
    original: Option<Original<'a>>,
    complaint: &'a str,
}

fn word(text: &str) -> (&str, &str) {
    let (word, rest) = text.split_once(char::is_whitespace).unwrap_or((text, ""));
    (word, rest.trim_start())
}

fn request<'a>(deps: &HostDeps, args: &'a str) -> Result<Request<'a>> {
    let mut rest = args.trim();
    let mut dir = None;
    let mut save = Save::Matched;
    let mut amend_name = None;
    while rest.starts_with("--") {
        let (option, tail) = word(rest);
        rest = tail;
        match option {
            "--" => break,
            "--project" if dir.is_none() => dir = Some(deps.cwd.join(CONFIG_DIR_NAME)),
            "--global" if dir.is_none() => dir = Some(deps.agent_dir.clone()),
            "--save-unmatched" if save == Save::Matched => save = Save::AlsoUnmatched,
            "--amend" if amend_name.is_none() => {
                let (name, tail) = word(rest);
                ensure!(!name.is_empty() && sanitize_name(name) == name, USAGE);
                amend_name = Some(name);
                rest = tail;
            }
            _ => bail!(USAGE),
        }
    }
    ensure!(!rest.is_empty(), USAGE);
    let dir = dir
        .unwrap_or_else(|| deps.cwd.join(CONFIG_DIR_NAME))
        .join("rules");
    let original = if let Some(name) = amend_name {
        let path = dir.join(format!("{name}.md"));
        let metadata = path
            .symlink_metadata()
            .with_context(|| format!("Cannot amend {}", path.display()))?;
        ensure!(
            metadata.is_file(),
            "Not a regular rule file: {}",
            path.display()
        );
        let markdown = std::fs::read_to_string(&path)
            .with_context(|| format!("Cannot read {}", path.display()))?;
        let rule = Rule::from_markdown(&markdown)?;
        ensure!(rule.name == name, "Rule name differs from {name}");
        Some(Original {
            name,
            repeat_gap: rule.repeat_gap,
            markdown,
        })
    } else {
        None
    };
    Ok(Request {
        dir,
        save,
        original,
        complaint: rest,
    })
}

impl Request<'_> {
    fn prompt(&self) -> Result<String> {
        let mut prompt = INSTRUCTIONS.to_owned();
        if ast::available() {
            prompt.push_str(AST_INSTRUCTIONS);
        }
        if let Some(original) = &self.original {
            writeln!(
                prompt,
                "\nPrevious rule:\n{}\nKeep the exact name {}. Apply the requested amendment:",
                original.markdown, original.name
            )?;
        } else {
            prompt.push_str("\nComplaint:\n");
        }
        prompt.push_str(self.complaint);
        Ok(prompt)
    }

    fn parse(&self, reply: &str) -> Result<Rule> {
        let mut rule = Rule::parse(reply)?;
        if let Some(original) = &self.original {
            ensure!(
                rule.name == original.name,
                "An amendment must keep the original name {}",
                original.name
            );
            rule.repeat_gap = original.repeat_gap;
        }
        Ok(rule)
    }

    fn report(&self, rule: &Rule, validation: &Validation, attempt: usize) -> Result<String> {
        // The verdict is derived once: the fixed not-saved message when the
        // rule stays out, `None` when it is saved (amended if there was an
        // original rule to amend).
        let (status, not_saved) = match validation {
            Validation::Matched => ("Matched earlier assistant output.", None),
            Validation::Miss(reason) => (
                reason.as_str(),
                (self.save == Save::Matched).then_some(
                    "Rule not saved. Use --save-unmatched to allow an unconfirmed rule.",
                ),
            ),
            Validation::Unavailable(reason) => (reason.as_str(), Some("Rule not saved.")),
        };
        let action = if let Some(message) = not_saved {
            message.to_owned()
        } else {
            let path = match &self.original {
                Some(original) => amend(&self.dir, rule, &original.markdown)?,
                None => save(&self.dir, rule)?,
            };
            format!("Saved rule to {}.", path.display())
        };
        Ok(format!(
            "{action} Attempt {attempt}/{MAX_ATTEMPTS}: {status}\n\n{}",
            rule.markdown()
        ))
    }
}

enum Validation {
    Matched,
    Miss(String),
    Unavailable(String),
}

#[tracing::instrument(skip_all)]
async fn validate(
    deps: &HostDeps,
    model: &Model,
    rule: &Rule,
    history: &[Output],
    cx: &Context,
) -> Result<Validation> {
    let mut remaining = history.iter().rev();
    let Some(first) = remaining.find(|output| rule.matches(output)) else {
        return Ok(Validation::Miss(if history.is_empty() {
            "No earlier assistant outputs to check.".to_owned()
        } else {
            "No earlier assistant output matched the scope and trigger. Check the tool name, file glob and literal content.".to_owned()
        }));
    };
    let Some(question) = &rule.question else {
        return Ok(std::iter::once(first)
            .chain(remaining.filter(|output| rule.matches(output)))
            .find_map(|output| rule.scope_feedback(output))
            .map_or(Validation::Matched, Validation::Miss));
    };
    let selector = model_selector(model);
    let settings = deps.settings.manager();
    let mut next = Some(first);
    for _ in 0..MAX_JUDGED_OUTPUTS {
        let Some(output) = next
            .take()
            .or_else(|| remaining.find(|output| rule.matches(output)))
        else {
            break;
        };
        ensure!(!cx.aborted(), "Rule generation cancelled");
        match judge(
            &deps.models,
            &settings,
            &deps.agent_dir,
            &selector,
            question,
            output,
            cx,
        )
        .await
        {
            Ok(true) => return Ok(Validation::Matched),
            Ok(false) => (),
            Err(error) => {
                return Ok(Validation::Unavailable(format!(
                    "Could not judge the rule: {error:#}"
                )))
            }
        }
    }
    Ok(Validation::Miss("The judge answered no for every in-scope output checked. Rephrase the question or use a precise pattern.".to_owned()))
}

fn reply_text(reply: &AssistantMessage) -> Result<String> {
    match reply.stop_reason {
        StopReason::Error | StopReason::Aborted | StopReason::Pending | StopReason::Deferred => {
            bail!(
                "Rule generation failed: {}",
                reply
                    .error_message
                    .as_deref()
                    .unwrap_or_else(|| reply.stop_reason.as_str())
            )
        }
        StopReason::Stop | StopReason::Length | StopReason::ToolUse => Ok(reply
            .content
            .iter()
            .filter_map(|block| match block {
                AssistantContentBlock::Text(text) => Some(text.text.as_ref()),
                AssistantContentBlock::Thinking(_) | AssistantContentBlock::ToolCall(_) => None,
            })
            .collect()),
    }
}

/// The conversation prefix and its outputs stay fixed across all attempts.
#[tracing::instrument(skip_all)]
pub(crate) async fn generate(
    deps: &HostDeps,
    conversation: &Conversation,
    args: &str,
    cx: &Context,
) -> Result<String> {
    let request = request(deps, args)?;
    let Continuation {
        model,
        messages,
        mut options,
    } = conversation
        .continuation(cx)
        .await?
        .context("No active model available for /rules.")?;
    options.stream.request.signal = cx.abort_signal();
    let history: Vec<_> = messages
        .iter()
        .filter_map(Message::as_assistant)
        .flat_map(outputs)
        .filter(|output| !output.content.is_empty())
        .collect();
    let mut prefix = match deps.optchat.get().and_then(Weak::upgrade) {
        Some(chat) => chat.side_request(conversation.id(), messages, cx).await?,
        None => messages,
    };
    let mut prompt = request.prompt()?;
    let mut last_candidate = None;
    let mut failure = String::new();
    for attempt in 1..=MAX_ATTEMPTS {
        ensure!(!cx.aborted(), "Rule generation cancelled");
        let (mut messages, text) = if attempt == MAX_ATTEMPTS {
            (std::mem::take(&mut prefix), std::mem::take(&mut prompt))
        } else {
            (prefix.clone(), prompt.clone())
        };
        messages.push(Message::User(UserMessage {
            content: UserContent::Text(text),
            timestamp: now_millis(),
        }));
        let context = eukhe_types::pi_ai::Context {
            messages,
            tools: None,
            system_prompt: None,
        };
        let reply = reply_text(
            &deps
                .models
                .complete_simple(&model, context, options.clone().into())
                .await,
        )?;
        ensure!(!cx.aborted(), "Rule generation cancelled");
        match request.parse(&reply) {
            Err(error) => failure = format!("Invalid rule: {error:#}"),
            Ok(rule) => {
                let validation = validate(deps, &model, &rule, &history, cx).await?;
                if let Validation::Miss(reason) = &validation {
                    if let Some(repaired) = rule.repaired() {
                        let repaired_validation =
                            validate(deps, &model, &repaired, &history, cx).await?;
                        if matches!(repaired_validation, Validation::Matched) {
                            last_candidate = Some((repaired, repaired_validation, attempt));
                            break;
                        }
                    }
                    failure.clone_from(reason);
                    last_candidate = Some((rule, validation, attempt));
                    if history.is_empty() {
                        break;
                    }
                } else {
                    last_candidate = Some((rule, validation, attempt));
                    break;
                }
            }
        }
        if attempt < MAX_ATTEMPTS {
            writeln!(
                prompt,
                "\n\nAttempt {attempt} failed: {failure}\nFailed candidate:\n{reply}"
            )?;
            if attempt == 1 && !history.is_empty() {
                prompt.push_str("Recent assistant outputs as checked:\n");
                for output in history.iter().rev().take(5) {
                    writeln!(
                        prompt,
                        "- {} {}: {:.260}",
                        output.scope,
                        output.path.as_deref().unwrap_or_default(),
                        output.content
                    )?;
                }
            }
            prompt.push_str("Regenerate one corrected JSON object. Fix the failures above; do not repeat failed scopes or triggers.");
        }
    }
    ensure!(!cx.aborted(), "Rule generation cancelled");
    let (rule, validation, attempt) = last_candidate
        .with_context(|| format!("No valid rule after {MAX_ATTEMPTS} attempts. {failure}"))?;
    request.report(&rule, &validation, attempt)
}
