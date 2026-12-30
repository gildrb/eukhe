use super::custom_content_text;
use super::render::{card_rows, markdown_card, truncate_text};
use crate::preferences::theme::{Theme, ThemeColor};
use crate::render::rows::Gutter;
use crate::render::width::{str_width, truncate_to_width, wrap_text};
use crate::transcript::chat::Detail;
use crate::{Line, Span};
use eukhe_types::ai::UserContent;
use eukhe_types::custom_type::CustomType;
use eukhe_types::input_origin::{AutonomousNudge, InputOrigin};
use serde_json::Value;

const RULE_INJECTION_TYPE: &str = "ttsr-injection";

#[derive(Debug, Clone, PartialEq)]
pub struct InjectedPromptRow {
  pub kind: InjectedPromptKind,
  pub body: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum InjectedPromptKind {
  Heartbeat {
    schedule: Option<String>,
  },
  Goal {
    kind: Option<String>,
    objective: Option<String>,
  },
  KernelRestored {
    restored: bool,
  },
  PythonSkillsUnavailable {
    skills: Vec<String>,
  },
  Continuation {
    origin: ContinuationOrigin,
  },
  RuleInjection {
    rules: Vec<RuleInjection>,
  },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuleInjection {
  pub rule: String,
  pub reason: Option<RuleInjectionReason>,
  pub trigger: Option<String>,
  pub location: Option<String>,
  pub body: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RuleInjectionReason {
  Interrupted,
  Warning,
}

struct RuleParts {
  opening: &'static str,
  closing: &'static str,
  label: &'static str,
}

impl RuleInjectionReason {
  const ALL: [Self; 2] = [Self::Interrupted, Self::Warning];

  const fn parts(self) -> RuleParts {
    match self {
      Self::Interrupted => RuleParts {
        opening: "<system-interrupt",
        closing: "</system-interrupt>",
        label: "interrupted",
      },
      Self::Warning => RuleParts {
        opening: "<system-reminder",
        closing: "</system-reminder>",
        label: "warning",
      },
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContinuationOrigin {
  Director,
  Autonomous,
  QuotaResume,
  CompactionResume,
}

impl ContinuationOrigin {
  fn of(custom_type: &CustomType) -> Option<Self> {
    [
      (InputOrigin::Director, Self::Director),
      (
        InputOrigin::Autonomous {
          nudge: AutonomousNudge::Continuation,
        },
        Self::Autonomous,
      ),
      (InputOrigin::QuotaResume, Self::QuotaResume),
      (InputOrigin::CompactionResume, Self::CompactionResume),
    ]
    .into_iter()
    .find_map(|(input, origin)| {
      (input.hidden_custom_type() == Some(custom_type.as_str())).then_some(origin)
    })
  }

  #[must_use]
  pub fn label(self) -> &'static str {
    match self {
      Self::Director => "[reminder]",
      Self::Autonomous => "[auto]",
      Self::QuotaResume => "[resume]",
      Self::CompactionResume => "[compaction]",
    }
  }
}

fn continuation_row(custom_type: &CustomType, content: &UserContent) -> Option<InjectedPromptRow> {
  let origin = ContinuationOrigin::of(custom_type)?;
  let text = custom_content_text(content);
  Some(InjectedPromptRow {
    kind: InjectedPromptKind::Continuation { origin },
    body: Some(unwrapped(&text).to_string()),
  })
}

pub(crate) fn injected_row(
  custom_type: &CustomType,
  content: &UserContent,
  details: Option<&Value>,
) -> Option<InjectedPromptRow> {
  if let Some(row) = continuation_row(custom_type, content) {
    return Some(row);
  }
  if custom_type.as_str() != RULE_INJECTION_TYPE {
    return None;
  }
  Some(rule_injection_row(content, details))
}

fn rule_injection_row(content: &UserContent, details: Option<&Value>) -> InjectedPromptRow {
  let text = custom_content_text(content);
  let mut rules = parse_rule_blocks(&text);
  let parsed_any = !rules.is_empty();
  let names = rule_names(details);
  for (index, name) in names.iter().enumerate() {
    if let Some(rule) = rules.get_mut(index).filter(|rule| rule.rule.is_empty()) {
      rule.rule.clone_from(name);
    }
  }
  for name in names {
    if !rules.iter().any(|rule| rule.rule == name) {
      rules.push(RuleInjection {
        rule: name,
        reason: None,
        trigger: None,
        location: None,
        body: String::new(),
      });
    }
  }
  if !parsed_any && !text.trim().is_empty() {
    if let Some(first) = rules.first_mut() {
      first.body = text.trim().to_string();
    } else {
      rules.push(RuleInjection {
        rule: String::new(),
        reason: None,
        trigger: None,
        location: None,
        body: text.trim().to_string(),
      });
    }
  }
  InjectedPromptRow {
    kind: InjectedPromptKind::RuleInjection { rules },
    body: None,
  }
}

fn rule_names(details: Option<&Value>) -> Vec<String> {
  details
    .and_then(|details| details.get("rules"))
    .and_then(Value::as_array)
    .into_iter()
    .flatten()
    .filter_map(Value::as_str)
    .map(str::to_owned)
    .collect()
}

fn parse_rule_blocks(text: &str) -> Vec<RuleInjection> {
  let mut rules = Vec::new();
  let mut rest = text;
  while let Some((start, reason)) = find_rule_open(rest) {
    let tag_len = reason.parts().opening.len();
    let after_name = &rest[start + tag_len..];
    let Some(open_end) = open_tag_end(after_name) else {
      break;
    };
    let attrs = parse_attrs(&after_name[..open_end]);
    let after_open = &after_name[open_end + 1..];
    let closing = reason.parts().closing;
    let (body, next) = if let Some(close) = after_open.find(closing) {
      (&after_open[..close], &after_open[close + closing.len()..])
    } else {
      (after_open, "")
    };
    rules.push(RuleInjection {
      rule: attr(&attrs, "rule").unwrap_or_default().to_string(),
      reason: Some(reason),
      trigger: attr(&attrs, "trigger")
        .filter(|value| !value.is_empty())
        .map(str::to_owned),
      location: attr(&attrs, "where")
        .filter(|value| !value.is_empty())
        .map(str::to_owned),
      body: body.trim().to_string(),
    });
    rest = next;
  }
  rules
}

fn find_rule_open(text: &str) -> Option<(usize, RuleInjectionReason)> {
  RuleInjectionReason::ALL
    .into_iter()
    .filter_map(|reason| {
      let opening = reason.parts().opening;
      let index = text.find(opening)?;
      let after = &text[index + opening.len()..];
      after
        .chars()
        .next()
        .is_some_and(|ch| ch.is_whitespace() || ch == '>')
        .then_some((index, reason))
    })
    .min_by_key(|(index, _)| *index)
}

fn open_tag_end(text: &str) -> Option<usize> {
  let mut quote = None;
  for (index, ch) in text.char_indices() {
    match quote {
      Some(open) if ch == open => quote = None,
      None if ch == '"' || ch == '\'' => quote = Some(ch),
      None if ch == '>' => return Some(index),
      Some(_) | None => {}
    }
  }
  None
}

fn parse_attrs(raw: &str) -> Vec<(&str, &str)> {
  let mut attrs = Vec::new();
  let mut rest = raw.trim();
  while !rest.is_empty() {
    let Some(eq) = rest.find('=') else {
      break;
    };
    let key = rest[..eq].trim();
    let after_eq = rest[eq + 1..].trim_start();
    let Some(&first) = after_eq.as_bytes().first() else {
      break;
    };
    let (value, next) = if first == b'"' || first == b'\'' {
      let quote = first as char;
      if let Some(end) = after_eq[1..].find(quote) {
        (&after_eq[1..=end], &after_eq[end + 2..])
      } else {
        (&after_eq[1..], "")
      }
    } else {
      let end = after_eq.find(char::is_whitespace).unwrap_or(after_eq.len());
      (&after_eq[..end], &after_eq[end..])
    };
    if !key.is_empty() {
      attrs.push((key, value));
    }
    rest = next.trim_start();
  }
  attrs
}

fn attr<'a>(attrs: &[(&'a str, &'a str)], key: &str) -> Option<&'a str> {
  attrs
    .iter()
    .find(|(name, _)| *name == key)
    .map(|(_, value)| *value)
}

fn unwrapped(text: &str) -> &str {
  let trimmed = text.trim();
  trimmed
    .strip_prefix('<')
    .and_then(|rest| rest.split_once('>'))
    .filter(|(tag, _)| {
      !tag.is_empty()
        && tag
          .chars()
          .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    })
    .and_then(|(tag, inner)| inner.strip_suffix(&format!("</{tag}>")))
    .map_or(trimmed, str::trim)
}

fn is_header_line(line: &str) -> bool {
  let line = line.trim();
  line.starts_with('[') && line.ends_with(']')
}

pub(crate) fn render_injected_prompt(
  row: &InjectedPromptRow,
  detail: Detail,
  theme: &Theme,
  width: usize,
  leading: bool,
) -> Vec<Line> {
  let muted = theme.fg_style(ThemeColor::Muted);
  let dim = theme.fg_style(ThemeColor::Dim);
  let accent = theme.fg_style(ThemeColor::Accent);
  let header: Line = match &row.kind {
    InjectedPromptKind::Heartbeat { schedule } => vec![
      Span::styled(
        crate::render::glyphs::HEARTBEAT.to_string(),
        theme.fg_style(ThemeColor::Error),
      ),
      Span::raw(" "),
      Span::styled("Heartbeat prompt".to_string(), muted),
      Span::styled(crate::render::glyphs::SEP.to_string(), dim),
      Span::styled(heartbeat_schedule(schedule.as_deref()), muted),
    ],
    InjectedPromptKind::Goal { kind, objective } => {
      let mut spans: Line = vec![Span::styled(goal_label(kind.as_deref()), muted)];
      if let Some(objective) = objective {
        spans.push(Span::styled(goal_meta(objective), muted));
      }
      spans
    }
    InjectedPromptKind::KernelRestored { restored } => vec![
      Span::styled(crate::render::glyphs::NOTICE.to_string(), accent),
      Span::raw(" "),
      Span::styled(
        if *restored {
          "Restored Python kernel state"
        } else {
          "Started fresh Python kernel"
        }
        .to_string(),
        muted,
      ),
    ],
    InjectedPromptKind::PythonSkillsUnavailable { skills } => {
      let mut spans = vec![Span::styled("Python skills unavailable".to_string(), muted)];
      if !skills.is_empty() {
        spans.push(Span::styled(
          format!(
            " - {}",
            truncate_text(&skills.join(", "), 62, crate::render::glyphs::ELLIPSIS)
          ),
          dim,
        ));
      }
      spans
    }
    InjectedPromptKind::Continuation { origin } => {
      let label = Span::styled(origin.label(), dim);
      let mut out = card_rows(leading);
      out.extend(continuation_rows(
        label,
        row.body.as_deref().unwrap_or_default(),
        detail,
        theme,
        width,
      ));
      return out;
    }
    InjectedPromptKind::RuleInjection { rules } => {
      let mut out = card_rows(leading);
      for rule in rules {
        out.extend(rule_injection_rows(rule, detail, theme, width));
      }
      return out;
    }
  };
  markdown_card(&header, row.body.as_deref(), detail, theme, width, leading)
}

fn rule_injection_rows(
  rule: &RuleInjection,
  detail: Detail,
  theme: &Theme,
  width: usize,
) -> Vec<Line> {
  let dim = theme.fg_style(ThemeColor::Dim);
  let muted = theme.fg_style(ThemeColor::Muted);
  let header = rule_header(rule);
  let lines = wrap_text(&header, Gutter::Step.body_width(width))
    .into_iter()
    .map(|line| {
      let text = line
        .into_iter()
        .map(|span| span.content)
        .collect::<Vec<_>>()
        .concat();
      vec![Span::styled(text, muted)]
    })
    .collect();
  let mut out = Gutter::Step.place(
    Some(Span::styled("[rule]".to_string(), dim)),
    lines,
    theme,
    width,
  );
  if detail.tool_output_expanded() && !rule.body.is_empty() {
    let mut md = crate::render::markdown::MarkdownStyle::from_theme(theme);
    md.body = theme.fg_style(ThemeColor::CustomMessageText);
    let body = crate::render::markdown::render_markdown(
      &rule.body,
      Gutter::StepQuote.body_width(width),
      &md,
    );
    out.extend(Gutter::StepQuote.place(None, body, theme, width));
  }
  out
}

fn rule_header(rule: &RuleInjection) -> String {
  let mut parts = Vec::new();
  if !rule.rule.is_empty() {
    parts.push(rule.rule.clone());
  }
  if let Some(reason) = rule.reason {
    parts.push(reason.parts().label.to_string());
  }
  if let Some(location) = &rule.location {
    parts.push(format!("where: {location}"));
  }
  if let Some(trigger) = &rule.trigger {
    parts.push(format!("trigger: {trigger}"));
  }
  if parts.is_empty() {
    "rule".to_string()
  } else {
    parts.join(crate::render::glyphs::SEP)
  }
}

fn continuation_rows(
  label: Span,
  body: &str,
  detail: Detail,
  theme: &Theme,
  width: usize,
) -> Vec<Line> {
  let lead_width = Gutter::Step.mark_col() + str_width(&label.content) + 1;
  let first_width = width.saturating_sub(lead_width + 1).max(1);
  let hang_width = Gutter::Step.body_width(width);
  let lines: Vec<&str> = body
    .lines()
    .map(str::trim_end)
    .filter(|line| !line.trim().is_empty())
    .collect();
  let text: Vec<String> = if detail.tool_output_expanded() {
    let plain = |line: Line| line.into_iter().map(|span| span.content).collect();
    lines
      .iter()
      .enumerate()
      .flat_map(|(index, line)| wrap_text(line, if index == 0 { first_width } else { hang_width }))
      .map(plain)
      .collect()
  } else {
    let shown = lines
      .iter()
      .position(|line| !is_header_line(line))
      .unwrap_or_default();
    let first = lines.get(shown).copied().unwrap_or_default();
    let row = if shown + 1 < lines.len() {
      format!("{first} {}", crate::render::glyphs::ELLIPSIS)
    } else {
      first.to_string()
    };
    vec![truncate_to_width(
      &row,
      first_width,
      crate::render::glyphs::ELLIPSIS,
    )]
  };
  let mut rows: Vec<Line> = text
    .into_iter()
    .map(|row| vec![Span::styled(row, label.style)])
    .collect();
  if rows.is_empty() {
    rows.push(Vec::new());
  }
  Gutter::Step.place(Some(label), rows, theme, width)
}

fn heartbeat_schedule(schedule: Option<&str>) -> String {
  let trimmed = schedule.map_or("", str::trim);
  let compact = if trimmed.is_empty() {
    "prompt"
  } else if trimmed.get(..5).is_some_and(|prefix| {
    prefix.eq_ignore_ascii_case("every")
      && trimmed[5..].chars().next().is_some_and(char::is_whitespace)
  }) {
    trimmed[5..].trim_start()
  } else {
    trimmed
  };
  if compact == "prompt" {
    "scheduled".to_string()
  } else {
    format!("every {compact}")
  }
}

fn goal_label(kind: Option<&str>) -> String {
  match kind {
    Some("continuation") => "Goal continuation",
    Some("budget_limit") => "Goal budget limit",
    Some("objective_updated") => "Goal updated",
    _ => "Goal context",
  }
  .to_string()
}

fn goal_meta(objective: &str) -> String {
  let collapsed: String = objective.split_whitespace().collect::<Vec<_>>().join(" ");
  format!(
    " - {}",
    truncate_text(&collapsed, 70, crate::render::glyphs::ELLIPSIS)
  )
}

#[cfg(test)]
mod tests;
