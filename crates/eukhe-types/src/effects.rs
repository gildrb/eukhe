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
    match &self.agent {
      Some(agent) => format!(
        "- {} {} ({classes}; subagent {agent})",
        self.id,
        command_excerpt(&self.command)
      ),
      None => format!(
        "- {} {} ({classes})",
        self.id,
        command_excerpt(&self.command)
      ),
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
mod tests {
  use super::*;

  #[test]
  fn an_unknown_effect_round_trips_its_wire_form() {
    let open = serde_json::json!({
        "id": "tool:call-1",
        "kind": "tool",
        "what": "bash: make deploy",
        "at": 1_700_000_000_000.0,
        "cause": "notRepeatSafe",
        "settledRun": 3,
    });
    let effect: UnknownEffect = serde_json::from_value(open.clone()).expect("open effect");
    assert_eq!(
      effect,
      UnknownEffect {
        id: "tool:call-1".to_owned(),
        kind: EffectKind::Tool,
        what: "bash: make deploy".to_owned(),
        at: 1_700_000_000_000.0,
        cause: Some(UnknownCause::NotRepeatSafe),
        settled_run: Some(3),
        resolution: None,
      }
    );
    assert_eq!(serde_json::to_value(&effect).expect("encodes"), open);
    let settled = UnknownEffect {
      resolution: Some(EffectResolution::NotRun),
      ..effect
    };
    assert_eq!(
      serde_json::to_value(&settled).expect("encodes")["resolution"],
      "notRun"
    );
    let older = serde_json::json!({
        "id": "job:7",
        "kind": "job",
        "what": "cargo build",
        "at": 0.0,
    });
    assert_eq!(
      serde_json::from_value::<UnknownEffect>(older).expect("older effect"),
      UnknownEffect {
        id: "job:7".to_owned(),
        kind: EffectKind::Job,
        what: "cargo build".to_owned(),
        at: 0.0,
        cause: None,
        settled_run: None,
        resolution: None,
      }
    );
  }

  #[test]
  fn resolution_words_read_back() {
    for resolution in [EffectResolution::Ran, EffectResolution::NotRun] {
      assert_eq!(
        EffectResolution::from_word(resolution.word()),
        Some(resolution)
      );
    }
    assert_eq!(
      EffectResolution::from_word("NOT-RUN"),
      Some(EffectResolution::NotRun)
    );
    assert_eq!(EffectResolution::from_word("notRun"), None);
  }

  fn job(cause: Option<UnknownCause>, settled_run: Option<u64>) -> UnknownEffect {
    UnknownEffect {
      id: "job:7".to_owned(),
      kind: EffectKind::Job,
      what: "cargo build".to_owned(),
      at: 0.0,
      cause,
      settled_run,
      resolution: None,
    }
  }

  #[test]
  fn the_line_names_the_effect_and_its_state() {
    let effect = job(None, None);
    assert_eq!(effect.line(), "job:7 job treated-not-run cargo build");
    let ran = UnknownEffect {
      resolution: Some(EffectResolution::Ran),
      ..effect
    };
    assert_eq!(ran.line(), "job:7 job ran cargo build");
  }

  #[test]
  fn the_report_line_says_what_and_why() {
    let call = UnknownEffect {
      id: "tool:c1".to_owned(),
      kind: EffectKind::Tool,
      what: "bash: git push origin main".to_owned(),
      ..job(Some(UnknownCause::NotRepeatSafe), Some(1))
    };
    assert_eq!(
      [
        call.report_line(),
        job(Some(UnknownCause::RunStopped), Some(1)).report_line(),
        job(None, None).report_line(),
      ],
      [
        "- bash: git push origin main (cut by a crash; not safe to repeat)",
        "- background job: cargo build (cut by a crash; its run was stopped)",
        "- background job: cargo build (cut by a crash)",
      ]
    );
  }

  fn ran(id: &str, command: &str, classes: &[EffectClass], agent: Option<&str>) -> RanEffect {
    RanEffect {
      id: id.to_owned(),
      key: format!("s1:{id}:0"),
      run: 2,
      kind: RanKind::ShellStep,
      command: command.to_owned(),
      classes: classes.to_vec(),
      agent: agent.map(str::to_owned),
      session_id: "s1".into(),
      at_ms: 5,
    }
  }

  #[test]
  fn a_ran_effect_round_trips_its_wire_form() {
    let wire = serde_json::json!({
        "id": "e1",
        "key": "s1:e1:0",
        "run": 2,
        "kind": "shellStep",
        "command": "git push origin main",
        "classes": ["net"],
        "sessionId": "s1",
        "atMs": 5,
    });
    let effect = ran("e1", "git push origin main", &[EffectClass::Net], None);
    assert_eq!(serde_json::to_value(&effect).expect("encodes"), wire);
    assert_eq!(
      serde_json::from_value::<RanEffect>(wire).expect("decodes"),
      effect
    );
  }

  #[test]
  fn the_report_line_names_the_classes_and_the_subagent() {
    assert_eq!(
      ran("e3", "git push origin main", &[EffectClass::Net], None).report_line(),
      "- e3 git push origin main (net)"
    );
    assert_eq!(
      ran(
        "e4",
        "curl -X POST https://x",
        &[EffectClass::Exec, EffectClass::Net],
        Some("fix-tests")
      )
      .report_line(),
      "- e4 curl -X POST https://x (exec+net; subagent fix-tests)"
    );
  }

  #[test]
  fn the_tool_note_names_the_effect() {
    assert_eq!(
      ran("e3", "git push origin main", &[EffectClass::Net], None).tool_note(),
      "[irreversible: e3 git push origin main (net)]"
    );
  }

  #[test]
  fn the_run_report_text_has_a_section_per_list() {
    let push = ran("e1", "git push", &[EffectClass::Net], None);
    let unknown = job(Some(UnknownCause::NotRepeatSafe), Some(2));
    assert_eq!(
      [
        run_report_text(&RunReport::default()),
        run_report_text(&RunReport {
          ran: vec![push.clone()],
          unknown: Vec::new(),
        }),
        run_report_text(&RunReport {
          ran: Vec::new(),
          unknown: vec![unknown.clone()],
        }),
        run_report_text(&RunReport {
          ran: vec![push],
          unknown: vec![unknown],
        }),
      ],
      [
        None,
        Some("Irreversible effects ran this run:\n- e1 git push (net)".to_owned()),
        Some(
          "Unknown after a crash, treated as not run:\n- background job: cargo build \
                     (cut by a crash; not safe to repeat)"
            .to_owned()
        ),
        Some(
          "Irreversible effects ran this run:\n- e1 git push (net)\nUnknown after a \
                     crash, treated as not run:\n- background job: cargo build (cut by a crash; \
                     not safe to repeat)"
            .to_owned()
        ),
      ]
    );
  }
  #[test]
  fn the_run_notice_counts() {
    assert_eq!(
      [
        run_notice_text(0, 0),
        run_notice_text(1, 0),
        run_notice_text(2, 0),
        run_notice_text(0, 1),
        run_notice_text(2, 3),
      ],
      [
        None,
        Some("1 irreversible effect ran this run - /effects lists it".to_owned()),
        Some("2 irreversible effects ran this run - /effects lists them".to_owned()),
        Some("1 step unknown after a crash, treated as not run - /effects lists it".to_owned()),
        Some(
          "2 irreversible effects and 3 unknown steps ran this run - /effects lists \
                     them"
            .to_owned()
        ),
      ]
    );
  }

  #[test]
  fn the_ledger_text_lists_every_effect() {
    let remove = ran(
      "e2",
      "rm -rf /tmp/x",
      &[EffectClass::Write, EffectClass::Outside],
      Some("cleaner"),
    );
    assert_eq!(
      [
        ledger_text(&[]),
        ledger_text(&[ran("e1", "git push", &[EffectClass::Net], None), remove]),
      ],
      [
        "No irreversible effect ran in this session.".to_owned(),
        "Irreversible effects ran in this session:\n- e1 git push (net)\n- e2 rm -rf /tmp/x \
                 (write+outside; subagent cleaner)"
          .to_owned(),
      ]
    );
  }

  #[test]
  fn a_run_reports_only_the_steps_it_settled() {
    let request = UnknownEffect {
      id: "request:4:0".to_owned(),
      kind: EffectKind::Request,
      ..job(Some(UnknownCause::NoDedup), Some(2))
    };
    let earlier = UnknownEffect {
      id: "job:1".to_owned(),
      ..job(Some(UnknownCause::NotRepeatSafe), Some(1))
    };
    let first = UnknownEffect {
      id: "job:2".to_owned(),
      ..job(Some(UnknownCause::NotRepeatSafe), Some(2))
    };
    let second = UnknownEffect {
      id: "tool:c3".to_owned(),
      kind: EffectKind::Write,
      ..job(Some(UnknownCause::NotRepeatSafe), Some(2))
    };
    let ledger = [earlier, first.clone(), request, second.clone()];
    assert_eq!(
      treated_not_run(&ledger, 2).cloned().collect::<Vec<_>>(),
      [first, second]
    );
  }

  #[test]
  fn shell_effects_map_to_their_classes() {
    assert_eq!(
      EffectClass::of_shell(ShellEffects::of(&ShellEffect::ALL)),
      EffectClass::ALL[..7].to_vec()
    );
  }

  #[test]
  fn a_multi_line_command_reports_its_first_non_empty_line() {
    let command = "\nline one is setup\nline two runs the deploy\nline three cleans up";
    let effect = ran("e5", command, &[EffectClass::Exec, EffectClass::Net], None);
    assert_eq!(
      effect.report_line(),
      "- e5 line one is setup ... (+2 more lines) (exec+net)"
    );
    assert_eq!(effect.command, command);
  }

  #[test]
  fn a_long_command_is_cut_at_the_cap() {
    let long = "curl -X POST ".to_owned() + &"a".repeat(120);
    let effect = ran("e6", &long, &[EffectClass::Net], None);
    assert_eq!(
      effect.report_line(),
      format!("- e6 {} ... (+1 more lines) (net)", &long[..100])
    );
    let effect = ran(
      "e7",
      &format!("{long}\necho done"),
      &[EffectClass::Net],
      None,
    );
    assert_eq!(
      effect.tool_note(),
      format!(
        "[irreversible: e7 {} ... (+2 more lines) (net)]",
        &long[..100]
      )
    );
  }

  #[test]
  fn a_short_command_reports_whole() {
    let effect = ran("e3", "git push origin main", &[EffectClass::Net], None);
    assert_eq!(effect.report_line(), "- e3 git push origin main (net)");
    assert_eq!(
      effect.tool_note(),
      "[irreversible: e3 git push origin main (net)]"
    );
  }
}
