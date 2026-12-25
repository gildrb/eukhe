use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::shell::{ShellEffect, ShellEffects};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum EffectKind {
  Tool,
  Request,
  Job,
  Write,
  Spawn,
  Fire,
  Message,
}

impl EffectKind {
  #[must_use]
  pub const fn name(self) -> &'static str {
    match self {
      Self::Tool => "tool",
      Self::Request => "request",
      Self::Job => "job",
      Self::Write => "write",
      Self::Spawn => "spawn",
      Self::Fire => "fire",
      Self::Message => "message",
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum EffectResolution {
  Ran,
  NotRun,
}

impl EffectResolution {
  #[must_use]
  pub const fn word(self) -> &'static str {
    match self {
      Self::Ran => "ran",
      Self::NotRun => "not-run",
    }
  }

  #[must_use]
  pub fn from_word(word: &str) -> Option<Self> {
    [Self::Ran, Self::NotRun]
      .into_iter()
      .find(|resolution| resolution.word().eq_ignore_ascii_case(word))
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum EffectClass {
  Read = 0,
  Write = 1,
  Exec = 2,
  Net = 3,
  Outside = 4,
  Protected = 5,
  Secret = 6,
  Unknown = 7,
}

impl EffectClass {
  pub const ALL: [Self; 8] = [
    Self::Read,
    Self::Write,
    Self::Exec,
    Self::Net,
    Self::Outside,
    Self::Protected,
    Self::Secret,
    Self::Unknown,
  ];

  #[must_use]
  pub fn code(self) -> u8 {
    self as u8
  }

  #[must_use]
  pub fn as_str(self) -> &'static str {
    match self {
      Self::Read => "read",
      Self::Write => "write",
      Self::Exec => "exec",
      Self::Net => "net",
      Self::Outside => "outside",
      Self::Protected => "protected",
      Self::Secret => "secret",
      Self::Unknown => "unknown",
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum UnknownCause {
  NotRepeatSafe,
  NoDedup,
  ResendsSpent,
  ToolGone,
  RunStopped,
}

impl UnknownCause {
  #[must_use]
  pub const fn text(self) -> &'static str {
    match self {
      Self::NotRepeatSafe => "cut by a crash; not safe to repeat",
      Self::NoDedup => "cut by a crash; its target declares no deduplication",
      Self::ResendsSpent => "cut by a crash; already sent again as often as allowed",
      Self::ToolGone => "cut by a crash; its tool is no longer offered",
      Self::RunStopped => "cut by a crash; its run was stopped",
    }
  }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UnknownEffect {
  pub id: String,
  pub kind: EffectKind,
  pub what: String,
  pub at: f64,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub cause: Option<UnknownCause>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub settled_run: Option<u64>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub resolution: Option<EffectResolution>,
}

impl UnknownEffect {
  #[must_use]
  pub fn is_open(&self) -> bool {
    self.resolution.is_none()
  }

  #[must_use]
  pub fn line(&self) -> String {
    let state = self
      .resolution
      .map_or("treated-not-run", EffectResolution::word);
    format!("{} {} {state} {}", self.id, self.kind.name(), self.what)
  }

  #[must_use]
  pub fn report_line(&self) -> String {
    let why = self.cause.map_or("cut by a crash", UnknownCause::text);
    let kind = match self.kind {
      EffectKind::Tool | EffectKind::Write => "",
      EffectKind::Request => "model request: ",
      EffectKind::Job => "background job: ",
      EffectKind::Spawn => "subagent: ",
      EffectKind::Fire => "scheduled fire: ",
      EffectKind::Message => "message: ",
    };
    format!("- {kind}{} ({why})", self.what)
  }
}

pub fn treated_not_run(
  effects: &[UnknownEffect],
  run: u64,
) -> impl Iterator<Item = &UnknownEffect> {
  effects
    .iter()
    .filter(move |effect| effect.settled_run == Some(run) && effect.kind != EffectKind::Request)
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UnknownEffectsReply {
  pub effects: Vec<UnknownEffect>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ResolvedEffectReply {
  pub effect: UnknownEffect,
}

impl EffectClass {
  #[must_use]
  pub fn of_shell(effects: ShellEffects) -> Vec<Self> {
    effects.iter().map(Self::of_shell_effect).collect()
  }

  pub(crate) fn of_shell_effect(effect: ShellEffect) -> Self {
    match effect {
      ShellEffect::Read => Self::Read,
      ShellEffect::Write => Self::Write,
      ShellEffect::Exec => Self::Exec,
      ShellEffect::Net => Self::Net,
      ShellEffect::Outside => Self::Outside,
      ShellEffect::Protected => Self::Protected,
      ShellEffect::Secret => Self::Secret,
    }
  }

  #[must_use]
  pub fn names(classes: &[Self]) -> String {
    classes
      .iter()
      .map(|class| class.as_str())
      .collect::<Vec<_>>()
      .join("+")
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RanKind {
  ShellStep,
  DocumentAccess,
  McpCall,
}

#[must_use]
pub fn command_excerpt(command: &str) -> std::borrow::Cow<'_, str> {
  let mut lines = command.lines();
  let head = lines
    .by_ref()
    .map(str::trim)
    .find(|line| !line.is_empty())
    .unwrap_or_default();
  let mut more = lines.count();
  let mut excerpt = head;
  if let Some((end, _)) = head.char_indices().nth(100) {
    excerpt = &head[..end];
    more += 1;
  }
  match more {
    0 => std::borrow::Cow::Borrowed(excerpt),
    n => std::borrow::Cow::Owned(format!("{excerpt} ... (+{n} more lines)")),
  }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RanEffect {
  pub id: String,
  pub key: String,
  pub run: u64,
  pub kind: RanKind,
  pub command: String,
  pub classes: Vec<EffectClass>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub agent: Option<String>,
  pub session_id: Arc<str>,
  pub at_ms: u64,
}

impl RanEffect {
  #[must_use]
  pub fn report_line(&self) -> String {
    let classes = EffectClass::names(&self.classes);
    if let Some(agent) = &self.agent {
      format!(
        "- {} {} ({classes}; subagent {agent})",
        self.id,
        command_excerpt(&self.command)
      )
    } else {
      format!(
        "- {} {} ({classes})",
        self.id,
        command_excerpt(&self.command)
      )
    }
  }

  #[must_use]
  pub fn tool_note(&self) -> String {
    format!(
      "[irreversible: {} {} ({})]",
      self.id,
      command_excerpt(&self.command),
      EffectClass::names(&self.classes)
    )
  }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RanEffectDraft {
  pub key: String,
  pub kind: RanKind,
  pub command: String,
  pub classes: Vec<EffectClass>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub agent: Option<String>,
  pub session_id: Arc<str>,
  pub at_ms: u64,
}

impl RanEffectDraft {
  #[must_use]
  pub fn recorded(self, number: u64, run: u64) -> RanEffect {
    RanEffect {
      id: format!("e{number}"),
      key: self.key,
      run,
      kind: self.kind,
      command: self.command,
      classes: self.classes,
      agent: self.agent,
      session_id: self.session_id,
      at_ms: self.at_ms,
    }
  }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct RunReport {
  pub ran: Vec<RanEffect>,
  pub unknown: Vec<UnknownEffect>,
}

#[must_use]
pub fn run_report_text(report: &RunReport) -> Option<String> {
  let ran = (!report.ran.is_empty()).then(|| {
    std::iter::once("Irreversible effects ran this run:".to_owned())
      .chain(report.ran.iter().map(RanEffect::report_line))
  });
  let unknown = (!report.unknown.is_empty()).then(|| {
    std::iter::once("Unknown after a crash, treated as not run:".to_owned())
      .chain(report.unknown.iter().map(UnknownEffect::report_line))
  });
  let lines: Vec<String> = ran
    .into_iter()
    .flatten()
    .chain(unknown.into_iter().flatten())
    .collect();
  (!lines.is_empty()).then(|| lines.join("\n"))
}

#[must_use]
pub fn run_notice_text(ran: usize, unknown: usize) -> Option<String> {
  fn plural<'a>(n: usize, one: &'a str, many: &'a str) -> &'a str {
    if n == 1 {
      one
    } else {
      many
    }
  }
  match (ran, unknown) {
    (0, 0) => None,
    (ran, 0) => Some(format!(
      "{ran} irreversible {} ran this run{}",
      plural(ran, "effect", "effects"),
      plural(ran, " - /effects lists it", " - /effects lists them")
    )),
    (0, unknown) => Some(format!(
      "{unknown} {} unknown after a crash, treated as not run{}",
      plural(unknown, "step", "steps"),
      plural(unknown, " - /effects lists it", " - /effects lists them")
    )),
    (ran, unknown) => Some(format!(
      "{ran} irreversible {} and {unknown} unknown {} ran this run - /effects lists them",
      plural(ran, "effect", "effects"),
      plural(unknown, "step", "steps")
    )),
  }
}

#[must_use]
pub fn ledger_text(ran: &[RanEffect]) -> String {
  if ran.is_empty() {
    return "No irreversible effect ran in this session.".to_owned();
  }
  std::iter::once("Irreversible effects ran in this session:".to_owned())
    .chain(ran.iter().map(RanEffect::report_line))
    .collect::<Vec<_>>()
    .join("\n")
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RanEffectsReply {
  pub effects: Vec<RanEffect>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EditorPermissionRequest {
  pub request_id: String,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub tool_call_id: Option<String>,
  pub command: String,
  pub classes: Vec<EffectClass>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub agent: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EditorVerdict {
  Allow,
  Reject,
  Unsupported,
}

#[cfg(test)]
#[path = "effects_tests.rs"]
mod tests;
