//! Injected-prompt rows (TS `InjectedPromptMessageComponent`): the kind's
//! header line, plus the guttered markdown body in the expanded view.
//! Decode maps each custom type to its kind (TS `isInjectedPromptMessage`);
//! the render ports each header shape and the expand contract.
//!
//! The RLM child status notices left this class (the operator's 2026-10-01
//! directive: "the factory child status notices should be like subagent
//! messages not user messages" -- a spawned child's exit status is
//! child-originated mail, so those rows render in the `agent_message`
//! class now, superseding the 2026-09-23 diamond-row divergence): the
//! kinds here are the engine-injected turn prompts only -- the heartbeat
//! prompt, the goal context, the kernel-state restore, the
//! skills-unavailable report, and the engine continuations.
//!
//! The engine continuations (the Director's reminders, autonomous
//! continuations, the quota and compaction resumes) arrive as hidden
//! custom messages; each shows as one dim `[<label>] <first line>` row at
//! the step column, the whole body at `all`. Goal prompts and engine
//! bookkeeping (`harness_digest`, refine results) stay hidden.
//!
//! Second divergence (operator directive 2026-09-23): the heartbeat prompt
//! row renders the `o` clock glyph -- the unified activity dock's
//! Heartbeats group icon (`chrome.rs::render_activity_dock`) -- where the
//! TS binary still renders a heart. The TS side is expected to
//! adopt the same glyph.

use super::custom_content_text;
use super::render::{card_rows, markdown_card, truncate_text};
use crate::chat::Detail;
use crate::rows::Gutter;
use crate::theme::{Theme, ThemeColor};
use crate::width::{str_width, truncate_to_width, wrap_text};
use crate::{Line, Span};
use eukhe_types::ai::UserContent;
use eukhe_types::custom_type::CustomType;
use eukhe_types::input_origin::{AutonomousNudge, InputOrigin};
use serde_json::Value;

const RULE_INJECTION_TYPE: &str = "ttsr-injection";

/// One injected prompt row (TS `InjectedPromptMessageComponent`); the kind
/// picks the header shape, `body` renders as markdown when expanded.
#[derive(Debug, Clone, PartialEq)]
pub struct InjectedPromptRow {
    pub kind: InjectedPromptKind,
    /// Markdown body (`None` renders nothing extra when expanded).
    pub body: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum InjectedPromptKind {
    /// `o Heartbeat prompt * <schedule>` (error pulse, muted label; the
    /// clock glyph is the dock's Heartbeats icon -- the operator-directed
    /// divergence in the module docs).
    Heartbeat { schedule: Option<String> },
    /// `<goal label>[ * <objective preview>]` (muted; TS `goalLabel`/`metaText`).
    Goal {
        kind: Option<String>,
        objective: Option<String>,
    },
    /// `* Restored Python kernel state` / `* Started fresh Python kernel`.
    KernelRestored { restored: bool },
    /// `Python skills unavailable * <skill names>` (muted label, dim
    /// names; TS PR #2381's header -- no marker glyph), expandable to the
    /// full report.
    PythonSkillsUnavailable { skills: Vec<String> },
    /// `[<label>] <first body line>` (dim): an engine continuation the
    /// model read as user input.
    Continuation { origin: ContinuationOrigin },
    /// `[rule] <name> - <reason> - where: <place> - trigger: <pattern>`:
    /// a hidden user-rule feedback injection, one row per matched rule,
    /// with its instruction and rule body expanded at `all`.
    RuleInjection { rules: Vec<RuleInjection> },
}

/// One matched user rule carried by a hidden `ttsr-injection` custom
/// message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuleInjection {
    pub rule: String,
    /// `None` when only `details.rules` names the rule and the content has
    /// no parseable feedback block.
    pub reason: Option<RuleInjectionReason>,
    pub trigger: Option<String>,
    pub location: Option<String>,
    pub body: String,
}

/// Which feedback block the rule engine emitted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RuleInjectionReason {
    /// `<system-interrupt>`: the output was interrupted.
    Interrupted,
    /// `<system-reminder>`: the judge flagged the output without
    /// interrupting it.
    Warning,
}

impl RuleInjectionReason {
    const ALL: [Self; 2] = [Self::Interrupted, Self::Warning];

    const fn opening(self) -> &'static str {
        match self {
            Self::Interrupted => "<system-interrupt",
            Self::Warning => "<system-reminder",
        }
    }

    const fn closing(self) -> &'static str {
        match self {
            Self::Interrupted => "</system-interrupt>",
            Self::Warning => "</system-reminder>",
        }
    }

    const fn label(self) -> &'static str {
        match self {
            Self::Interrupted => "interrupted",
            Self::Warning => "warning",
        }
    }
}

/// The engine continuations a transcript shows: the allow-list over
/// `InputOrigin::hidden_custom_type`. Goal prompts and every other hidden
/// type stay out of the transcript.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContinuationOrigin {
    /// A Director layer's continuation (`[reminder]`).
    Director,
    /// An autonomous-mode continuation (`[auto]`).
    Autonomous,
    /// The marker that resumes a session the provider quota parked
    /// (`[resume]`).
    QuotaResume,
    /// The prompt that resumes a turn a compaction interrupted
    /// (`[compaction]`).
    CompactionResume,
}

impl ContinuationOrigin {
    /// The continuation whose hidden custom type is `custom_type`; `None`
    /// for every type off the allow-list.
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

    /// The row's bracketed label.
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

/// The row of an engine continuation (a hidden custom message on the
/// allow-list), its body the content without an enclosing `<tag>`
/// wrapper (`<system-reminder>`, `<provider_quota_resumed>`); `None` for
/// every other custom type.
fn continuation_row(custom_type: &CustomType, content: &UserContent) -> Option<InjectedPromptRow> {
    let origin = ContinuationOrigin::of(custom_type)?;
    let text = custom_content_text(content);
    Some(InjectedPromptRow {
        kind: InjectedPromptKind::Continuation { origin },
        body: Some(unwrapped(&text).to_string()),
    })
}

/// The injected row of a hidden custom message that must stay visible:
/// engine continuations and user-rule feedback. One decision point for
/// both, before the hidden-display filter in [`super::custom_message_entry`].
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
        let tag_len = reason.opening().len();
        let after_name = &rest[start + tag_len..];
        let Some(open_end) = open_tag_end(after_name) else {
            break;
        };
        let attrs = parse_attrs(&after_name[..open_end]);
        let after_open = &after_name[open_end + 1..];
        let closing = reason.closing();
        let (body, next) = match after_open.find(closing) {
            Some(close) => (&after_open[..close], &after_open[close + closing.len()..]),
            None => (after_open, ""),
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
            let opening = reason.opening();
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
            match after_eq[1..].find(quote) {
                Some(end) => (&after_eq[1..=end], &after_eq[end + 2..]),
                None => (&after_eq[1..], ""),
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

/// `text` trimmed, without one `<tag>...</tag>` pair around all of it.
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

/// A line that is only a bracketed header (`[autonomous-continuation]`):
/// the row's label already names it.
fn is_header_line(line: &str) -> bool {
    let line = line.trim();
    line.starts_with('[') && line.ends_with(']')
}

/// One injected-prompt row (TS `InjectedPromptMessageComponent`): a leading
/// blank unless `leading` is false (the row joins the injected row above
/// it), the kind's header, then the guttered markdown body below it when
/// expanded (the kernel-state row stays header-only in both states). A
/// continuation renders its dim gutter rows instead.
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
    // TS `InjectedPromptMessageComponent.updateDisplay`: the header always
    // renders; the expanded form adds the markdown body below it (the
    // kernel-state row stays header-only).
    let header: Line = match &row.kind {
        InjectedPromptKind::Heartbeat { schedule } => vec![
            // The o clock (the dock's Heartbeats icon), not the TS heart:
            // the operator-directed divergence in the module docs.
            Span::styled(
                crate::glyphs::HEARTBEAT.to_string(),
                theme.fg_style(ThemeColor::Error),
            ),
            Span::raw(" "),
            Span::styled("Heartbeat prompt".to_string(), muted),
            Span::styled(crate::glyphs::SEP.to_string(), dim),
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
            Span::styled(crate::glyphs::NOTICE.to_string(), accent),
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
                // TS `truncateToWidth(skills.join(", "),
                // max(20, 90 - "Python skills unavailable * ".length))` = 62.
                spans.push(Span::styled(
                    format!(
                        " - {}",
                        truncate_text(&skills.join(", "), 62, crate::glyphs::ELLIPSIS)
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

/// One matched rule: `[rule]` in the step column, attribution on the body
/// column, and the feedback body behind the quote bar at `all`.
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
        let mut md = crate::markdown::MarkdownStyle::from_theme(theme);
        md.body = theme.fg_style(ThemeColor::CustomMessageText);
        let body =
            crate::markdown::render_markdown(&rule.body, Gutter::StepQuote.body_width(width), &md);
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
        parts.push(reason.label().to_string());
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
        parts.join(crate::glyphs::SEP)
    }
}

/// A continuation's rows on the step gutter, in the label's style: the
/// label as the step mark, then the body's first line past its bracketed
/// headers, cut to the width (`...` when more lines follow); at `all`
/// every body line, wrapped rows hanging at the step's body column.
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
            .flat_map(|(index, line)| {
                wrap_text(line, if index == 0 { first_width } else { hang_width })
            })
            .map(plain)
            .collect()
    } else {
        let shown = lines
            .iter()
            .position(|line| !is_header_line(line))
            .unwrap_or_default();
        let first = lines.get(shown).copied().unwrap_or_default();
        let row = if shown + 1 < lines.len() {
            format!("{first} {}", crate::glyphs::ELLIPSIS)
        } else {
            first.to_string()
        };
        vec![truncate_to_width(
            &row,
            first_width,
            crate::glyphs::ELLIPSIS,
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

/// TS `heartbeatPromptSchedule` over `compactHeartbeatSchedule`: a blank
/// schedule shows as `scheduled` (the `prompt` compact form), every other
/// expression as `every <expression>` (a leading case-insensitive `every`
/// plus whitespace stripped from the stored expression first).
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

/// TS `goalLabel`.
fn goal_label(kind: Option<&str>) -> String {
    match kind {
        Some("continuation") => "Goal continuation",
        Some("budget_limit") => "Goal budget limit",
        Some("objective_updated") => "Goal updated",
        _ => "Goal context",
    }
    .to_string()
}

/// TS `metaText`: ` - <collapsed objective>` truncated to the TS budget
/// (`max(20, 90 - width("Goal continuation - "))` = 70) with the default
/// `...` ellipsis.
fn goal_meta(objective: &str) -> String {
    let collapsed: String = objective.split_whitespace().collect::<Vec<_>>().join(" ");
    format!(
        " - {}",
        truncate_text(&collapsed, 70, crate::glyphs::ELLIPSIS)
    )
}

#[cfg(test)]
mod tests {

    use super::*;
    use crate::chat::Detail;
    use crate::theme::{ColorMode, Theme};
    use crate::width::str_width;
    use crate::Span;

    fn theme() -> Theme {
        Theme::builtin("forge", ColorMode::TrueColor)
    }

    fn flat(row: &Line) -> String {
        row.iter().map(|s| s.content.as_str()).collect()
    }

    #[test]
    fn heartbeat_header_and_schedule_forms() {
        assert_eq!(heartbeat_schedule(Some("every 10m")), "every 10m");
        assert_eq!(heartbeat_schedule(Some("10m")), "every 10m");
        // TS `/^every\s+/i`: case-insensitive with any whitespace run;
        // `every` without whitespace stays part of the expression.
        assert_eq!(heartbeat_schedule(Some("EVERY  10m")), "every 10m");
        assert_eq!(heartbeat_schedule(Some("every10m")), "every every10m");
        assert_eq!(heartbeat_schedule(Some("prompt")), "scheduled");
        assert_eq!(heartbeat_schedule(Some("  ")), "scheduled");
        assert_eq!(heartbeat_schedule(None), "scheduled");
        let row = InjectedPromptRow {
            kind: InjectedPromptKind::Heartbeat {
                schedule: Some("every 10m".to_string()),
            },
            body: Some("nudge".to_string()),
        };
        let rows = render_injected_prompt(&row, Detail::Overview, &theme(), 60, true);
        assert_eq!(rows.len(), 2, "{rows:?}");
        assert_eq!(rows[0].len(), 0);
        assert_eq!(flat(&rows[1]).trim_end(), " @ Heartbeat prompt - every 10m");
        assert_eq!(
            rows[1][1],
            Span::styled("@".to_string(), theme().fg_style(ThemeColor::Error))
        );
    }

    #[test]
    fn goal_header_label_and_meta() {
        let row = InjectedPromptRow {
            kind: InjectedPromptKind::Goal {
                kind: Some("continuation".to_string()),
                objective: Some("ship it today".to_string()),
            },
            body: Some("continue".to_string()),
        };
        let rows = render_injected_prompt(&row, Detail::Overview, &theme(), 60, true);
        assert_eq!(
            flat(&rows[1]).trim_end(),
            " Goal continuation - ship it today"
        );
        // Budget-limit and objective-update kinds carry their own labels.
        for (kind, label) in [
            ("budget_limit", "Goal budget limit"),
            ("objective_updated", "Goal updated"),
            ("other", "Goal context"),
        ] {
            let row = InjectedPromptRow {
                kind: InjectedPromptKind::Goal {
                    kind: Some(kind.to_string()),
                    objective: None,
                },
                body: None,
            };
            let rows = render_injected_prompt(&row, Detail::Overview, &theme(), 60, true);
            assert_eq!(flat(&rows[1]).trim_end(), format!(" {label}"));
        }
        // A long objective truncates to the TS budget with the default
        // `...` ellipsis, after whitespace collapsing. TS `metaText`
        // truncates only the objective (70 columns); the rendered row
        // adds the 1-column inset plus the 20-column
        // `Goal continuation - ` prefix for a 91-wide line.
        let objective = format!("{} tail", "word ".repeat(15));
        let row = InjectedPromptRow {
            kind: InjectedPromptKind::Goal {
                kind: Some("continuation".to_string()),
                objective: Some(objective),
            },
            body: None,
        };
        let rows = render_injected_prompt(&row, Detail::Overview, &theme(), 120, true);
        let rendered = flat(&rows[1]);
        let meta = rendered.trim_end();
        assert!(meta.ends_with("..."), "ellipsized meta: {meta:?}");
        let visible: String = meta.trim_end_matches('.').to_string();
        let preview = visible.trim_end();
        assert_eq!(str_width(preview) + 3, 91, "meta {meta:?}");
        // The truncated objective alone stays within the TS budget.
        let prefix = " Goal continuation - ";
        assert_eq!(
            str_width(preview.trim_start_matches(prefix)) + 3,
            70,
            "objective {meta:?}"
        );
    }

    #[test]
    fn python_skills_unavailable_header_shapes() {
        // Collapsed: muted label + dim names (the TS header has no marker
        // glyph); no body.
        let row = InjectedPromptRow {
            kind: InjectedPromptKind::PythonSkillsUnavailable {
                skills: vec!["lookup".to_string(), "edit".to_string()],
            },
            body: Some("[python-skills-unavailable]\n\n...".to_string()),
        };
        let rows = render_injected_prompt(&row, Detail::Overview, &theme(), 80, true);
        assert_eq!(rows.len(), 2, "{rows:?}");
        assert_eq!(
            flat(&rows[1]).trim_end(),
            " Python skills unavailable - lookup, edit"
        );
        assert_eq!(rows[1][1].style, theme().fg_style(ThemeColor::Muted));
        assert_eq!(rows[1][2].style, theme().fg_style(ThemeColor::Dim));
        // Expanded: no hint, the full report renders as the body.
        let rows = render_injected_prompt(&row, Detail::All, &theme(), 80, true);
        assert!(rows.len() > 2, "body renders expanded: {rows:?}");
        assert_eq!(
            flat(&rows[1]).trim_end(),
            " Python skills unavailable - lookup, edit"
        );
        // The names truncate to the TS budget (62 columns, `...`).
        let long: Vec<String> = (0..12).map(|i| format!("skill-{i}")).collect();
        let row = InjectedPromptRow {
            kind: InjectedPromptKind::PythonSkillsUnavailable { skills: long },
            body: None,
        };
        let rows = render_injected_prompt(&row, Detail::Overview, &theme(), 120, true);
        let row_text = flat(&rows[1]);
        let meta = row_text.trim_end();
        let names = meta.trim_start_matches(" Python skills unavailable - ");
        assert_eq!(str_width(names), 62, "names width: {names}");
        assert!(names.ends_with("..."), "ellipsized names: {names}");
        // No skills details: the label alone.
        let row = InjectedPromptRow {
            kind: InjectedPromptKind::PythonSkillsUnavailable { skills: Vec::new() },
            body: None,
        };
        let rows = render_injected_prompt(&row, Detail::Overview, &theme(), 80, true);
        assert_eq!(flat(&rows[1]).trim_end(), " Python skills unavailable");
    }

    #[test]
    fn kernel_state_labels() {
        for (restored, label) in [
            (true, "Restored Python kernel state"),
            (false, "Started fresh Python kernel"),
        ] {
            let row = InjectedPromptRow {
                kind: InjectedPromptKind::KernelRestored { restored },
                body: None,
            };
            let rows = render_injected_prompt(&row, Detail::All, &theme(), 60, true);
            // Header only, no body even expanded.
            assert_eq!(rows.len(), 2, "{rows:?}");
            assert_eq!(flat(&rows[1]).trim_end(), format!(" * {label}"));
        }
    }

    fn continuation(custom_type: &str, content: &str) -> InjectedPromptRow {
        continuation_row(
            &CustomType::parse(custom_type),
            &UserContent::Text(content.to_string()),
        )
        .expect("a continuation on the allow-list")
    }

    fn texts(rows: &[Line]) -> Vec<String> {
        rows.iter()
            .map(|row| flat(row).trim_end().to_string())
            .collect()
    }

    /// Every engine continuation shows as one dim row at the step column:
    /// its label, then the body.
    #[test]
    fn continuations_render_one_dim_labelled_row() {
        for (custom_type, label) in [
            ("director_continuation", "[reminder]"),
            ("autonomous_continuation", "[auto]"),
            ("quota_resume", "[resume]"),
            ("compaction_resume", "[compaction]"),
        ] {
            let row = continuation(custom_type, "Run the tests before you answer.");
            for detail in [Detail::Overview, Detail::Details, Detail::All] {
                let rows = render_injected_prompt(&row, detail, &theme(), 100, true);
                assert_eq!(
                    texts(&rows),
                    vec![
                        String::new(),
                        format!("   {label} Run the tests before you answer.")
                    ],
                    "{custom_type} at {detail:?}"
                );
                assert_eq!(rows[1][1].style, theme().fg_style(ThemeColor::Dim));
            }
        }
    }

    /// The default levels show the body's first line (`...` when more
    /// follows, cut at the width); `all` shows the whole body. A
    /// `<system-reminder>` wrapper never shows.
    #[test]
    fn a_continuation_shows_its_first_line_until_all() {
        let row = continuation(
            "director_continuation",
            "<system-reminder>Run the tests.\n\nThen report the failures.</system-reminder>",
        );
        assert_eq!(
            row.body.as_deref(),
            Some("Run the tests.\n\nThen report the failures.")
        );
        let rows = render_injected_prompt(&row, Detail::Details, &theme(), 100, false);
        assert_eq!(texts(&rows), vec!["   [reminder] Run the tests. ..."]);
        let rows = render_injected_prompt(&row, Detail::All, &theme(), 100, false);
        assert_eq!(
            texts(&rows),
            vec![
                "   [reminder] Run the tests.",
                "     Then report the failures."
            ]
        );
        // A bracketed header line is the label's twin: the row starts past
        // it. An enclosing tag pair never shows.
        let row = continuation(
            "autonomous_continuation",
            "[autonomous-continuation]\n\nContinue until the tests pass.",
        );
        let rows = render_injected_prompt(&row, Detail::Overview, &theme(), 100, false);
        assert_eq!(
            texts(&rows),
            vec!["   [auto] Continue until the tests pass."]
        );
        let row = continuation(
            "quota_resume",
            "<provider_quota_resumed>\nThe usage limit was reset.\nContinue the task.\n</provider_quota_resumed>",
        );
        assert_eq!(
            row.body.as_deref(),
            Some("The usage limit was reset.\nContinue the task.")
        );
        let rows = render_injected_prompt(&row, Detail::Overview, &theme(), 100, false);
        assert_eq!(
            texts(&rows),
            vec!["   [resume] The usage limit was reset. ..."]
        );
        let row = continuation(
            "director_continuation",
            "[director: forced call to `lookup`]",
        );
        let rows = render_injected_prompt(&row, Detail::Overview, &theme(), 100, false);
        assert_eq!(
            texts(&rows),
            vec!["   [reminder] [director: forced call to `lookup`]"]
        );
        let row = continuation("autonomous_continuation", &"word ".repeat(40));
        let rows = render_injected_prompt(&row, Detail::Overview, &theme(), 40, false);
        let [cut] = texts(&rows).try_into().expect("one row");
        assert!(cut.starts_with("   [auto] word word"), "{cut:?}");
        assert!(cut.ends_with("..."), "{cut:?}");
        assert!(str_width(&cut) < 40, "{cut:?}");
        let rows = render_injected_prompt(&row, Detail::All, &theme(), 40, false);
        assert!(rows.len() > 1, "{rows:?}");
        assert!(texts(&rows)
            .iter()
            .all(|row| row.starts_with("   ") && str_width(row) < 40));
    }

    /// Goal prompts, displayed injected prompts and engine bookkeeping are
    /// off the allow-list.
    #[test]
    fn only_the_engine_continuations_are_on_the_allow_list() {
        for custom_type in [
            "goal_prompt",
            "goal_context",
            "heartbeat_prompt",
            "harness_digest",
            "refinement_notice",
            "session_slash_command_result",
            "eukhe.worker_recovery",
        ] {
            assert_eq!(
                continuation_row(
                    &CustomType::parse(custom_type),
                    &UserContent::Text("body".to_string())
                ),
                None,
                "{custom_type}"
            );
        }
    }

    fn rule_injection(content: &str, details: &serde_json::Value) -> InjectedPromptRow {
        injected_row(
            &CustomType::parse("ttsr-injection"),
            &UserContent::Text(content.to_string()),
            Some(details),
        )
        .expect("a rule injection row")
    }

    const TWO_RULES: &str = concat!(
        "<system-interrupt reason=\"rule_violation\" rule=\"no-rubber-stamp\" ",
        "trigger=\"rubber stamp\" where=\"text\">\n",
        "Output interrupted: violated a user-defined rule. Retry the response.\n\n",
        "Name the invariant replacing the branch.\n",
        "</system-interrupt>\n\n",
        "<system-reminder reason=\"rule_violation\" rule=\"evidence\" ",
        "trigger=\"probably\" where=\"tool:write on src/hello.rs\">\n",
        "A rule judge flagged the preceding output.\n\n",
        "Cite the line that proves the claim.\n",
        "</system-reminder>"
    );

    #[test]
    fn rule_injection_parses_each_feedback_block() {
        let row = rule_injection(
            TWO_RULES,
            &serde_json::json!({ "rules": ["no-rubber-stamp", "evidence"], "previous": [] }),
        );
        assert_eq!(
            row.kind,
            InjectedPromptKind::RuleInjection {
                rules: vec![
                    RuleInjection {
                        rule: "no-rubber-stamp".to_string(),
                        reason: Some(RuleInjectionReason::Interrupted),
                        trigger: Some("rubber stamp".to_string()),
                        location: Some("text".to_string()),
                        body: "Output interrupted: violated a user-defined rule. Retry the response.\n\nName the invariant replacing the branch.".to_string(),
                    },
                    RuleInjection {
                        rule: "evidence".to_string(),
                        reason: Some(RuleInjectionReason::Warning),
                        trigger: Some("probably".to_string()),
                        location: Some("tool:write on src/hello.rs".to_string()),
                        body: "A rule judge flagged the preceding output.\n\nCite the line that proves the claim.".to_string(),
                    },
                ],
            }
        );
    }

    #[test]
    fn rule_injection_headers_show_attribution_and_body_expands_at_all() {
        let row = rule_injection(
            TWO_RULES,
            &serde_json::json!({ "rules": ["no-rubber-stamp", "evidence"] }),
        );
        for detail in [Detail::Overview, Detail::Details] {
            let rows = render_injected_prompt(&row, detail, &theme(), 120, false);
            assert_eq!(
                texts(&rows),
                vec![
                    "   [rule] no-rubber-stamp - interrupted - where: text - trigger: rubber stamp",
                    "   [rule] evidence - warning - where: tool:write on src/hello.rs - trigger: probably",
                ],
                "{detail:?}"
            );
            assert!(texts(&rows)
                .iter()
                .all(|row| !row.contains("Name the invariant")));
        }
        let rows = render_injected_prompt(&row, Detail::All, &theme(), 120, false);
        let rendered = texts(&rows);
        let headers: Vec<&str> = rendered
            .iter()
            .filter(|row| row.starts_with("   [rule] "))
            .map(String::as_str)
            .collect();
        assert_eq!(
            headers,
            [
                "   [rule] no-rubber-stamp - interrupted - where: text - trigger: rubber stamp",
                "   [rule] evidence - warning - where: tool:write on src/hello.rs - trigger: probably",
            ]
        );
        assert!(
            rendered
                .iter()
                .any(|row| row.contains("Name the invariant replacing the branch.")),
            "{rendered:#?}"
        );
        assert!(
            rendered
                .iter()
                .any(|row| row.contains("Cite the line that proves the claim.")),
            "{rendered:#?}"
        );
        assert!(rendered
            .iter()
            .all(|row| { !row.contains("system-interrupt") && !row.contains("system-reminder") }));
        assert!(rendered
            .iter()
            .filter(|row| row.contains("Name the invariant"))
            .all(|row| row.starts_with("   | ")));
    }

    #[test]
    fn rule_injection_narrow_headers_wrap_without_losing_attribution() {
        let row = rule_injection(
            TWO_RULES,
            &serde_json::json!({ "rules": ["no-rubber-stamp", "evidence"] }),
        );
        let rows = render_injected_prompt(&row, Detail::Overview, &theme(), 30, false);
        assert!(rows.iter().all(|row| str_width(&flat(row)) <= 30));
        let joined = texts(&rows)
            .join(" ")
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        assert!(joined.contains("[rule] no-rubber-stamp"), "{joined}");
        assert!(joined.contains("interrupted"), "{joined}");
        assert!(joined.contains("where: text"), "{joined}");
        assert!(joined.contains("trigger: rubber stamp"), "{joined}");
    }

    #[test]
    fn rule_injection_handles_quoted_tags_and_malformed_blocks() {
        let row = rule_injection(
            concat!(
                "</system-interrupt>\n",
                "<system-reminder rule=\"quoted > attr\" trigger=\"a 'b' c\" ",
                "where=\"tool:write on src/hello.rs\">\n",
                "Keep <div>markup</div> and <not-a-rule> literal.\n",
                "</system-reminder>\n",
                "<system-interrupt rule=\"unclosed\">\n",
                "body without closing tag"
            ),
            &serde_json::json!({ "rules": "not-an-array" }),
        );
        assert_eq!(
            row.kind,
            InjectedPromptKind::RuleInjection {
                rules: vec![
                    RuleInjection {
                        rule: "quoted > attr".to_string(),
                        reason: Some(RuleInjectionReason::Warning),
                        trigger: Some("a 'b' c".to_string()),
                        location: Some("tool:write on src/hello.rs".to_string()),
                        body: "Keep <div>markup</div> and <not-a-rule> literal.".to_string(),
                    },
                    RuleInjection {
                        rule: "unclosed".to_string(),
                        reason: Some(RuleInjectionReason::Interrupted),
                        trigger: None,
                        location: None,
                        body: "body without closing tag".to_string(),
                    },
                ],
            }
        );
    }

    #[test]
    fn rule_injection_names_blocks_from_details_and_falls_back_on_unclosed_tags() {
        let named = rule_injection(
            "<system-reminder>\nbody\n</system-reminder>",
            &serde_json::json!({ "rules": ["named"] }),
        );
        assert_eq!(
            named.kind,
            InjectedPromptKind::RuleInjection {
                rules: vec![RuleInjection {
                    rule: "named".to_string(),
                    reason: Some(RuleInjectionReason::Warning),
                    trigger: None,
                    location: None,
                    body: "body".to_string(),
                }],
            }
        );
        let lookalike = rule_injection(
            "<system-interrupting>not a block</system-interrupting>",
            &serde_json::json!({}),
        );
        assert_eq!(
            lookalike.kind,
            InjectedPromptKind::RuleInjection {
                rules: vec![RuleInjection {
                    rule: String::new(),
                    reason: None,
                    trigger: None,
                    location: None,
                    body: "<system-interrupting>not a block</system-interrupting>".to_string(),
                }],
            }
        );
        let unclosed = rule_injection("<system-reminder rule=\"r\"", &serde_json::json!({}));
        assert_eq!(
            unclosed.kind,
            InjectedPromptKind::RuleInjection {
                rules: vec![RuleInjection {
                    rule: String::new(),
                    reason: None,
                    trigger: None,
                    location: None,
                    body: "<system-reminder rule=\"r\"".to_string(),
                }],
            }
        );
    }

    #[test]
    fn rule_injection_falls_back_to_details_names() {
        let row = rule_injection(
            "plain feedback without tags",
            &serde_json::json!({ "rules": ["from-details"] }),
        );
        assert_eq!(
            row.kind,
            InjectedPromptKind::RuleInjection {
                rules: vec![RuleInjection {
                    rule: "from-details".to_string(),
                    reason: None,
                    trigger: None,
                    location: None,
                    body: "plain feedback without tags".to_string(),
                }],
            }
        );
        let rows = render_injected_prompt(&row, Detail::All, &theme(), 80, false);
        let rendered = texts(&rows);
        assert_eq!(rendered[0], "   [rule] from-details");
        assert!(rendered
            .iter()
            .any(|row| row.contains("plain feedback without tags")));
    }
}
