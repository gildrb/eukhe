use crate::render::style::Style;
use crate::render::width::str_width;
use crate::{Line, Span};
use serde_json::Value;

use crate::preferences::theme::{Theme, ThemeColor};

fn truncate_to_width(value: &str, max_width: usize, ellipsis: &str) -> String {
  if str_width(value) <= max_width {
    return value.to_string();
  }
  if max_width == 0 {
    return String::new();
  }
  let mut out = String::new();
  for ch in value.chars() {
    if str_width(&out) + crate::render::width::char_width(ch) > max_width {
      break;
    }
    out.push(ch);
  }
  format!("{out}{ellipsis}")
}

#[derive(Debug, Clone, Default)]
pub struct ChromeState {
  pub version: String,
  pub cwd: String,
  pub model_id: Option<String>,
  pub model_provider: Option<String>,
  pub extra_metadata: Vec<(String, String)>,
  pub session_name: Option<String>,
  pub cost_usd: Option<f64>,
  pub cache_hit: Option<u64>,
  pub budget: Option<eukhe_types::budget::BudgetReport>,
  pub limits_on: bool,
  pub context: Option<ContextUsage>,
  pub git: Option<crate::status::git_placement::GitPlacement>,
  pub tray_depth: Option<u32>,
  pub memory: Option<crate::transcript::memory_block::MemoryGauge>,
  pub verification: Option<crate::status::status_line::Verification>,
  pub checks: Vec<String>,
  pub thinking_suffix: Option<String>,
  pub service_tier: Option<String>,
  pub tmux_notice: Option<String>,
  pub tray_override: Option<String>,
  pub dictation: Option<crate::input::dictation::Phase>,
  pub activity: Option<ActivityDock>,
  pub speed_text: Option<String>,
  pub speed: Option<crate::status::gen_speed::SpeedPhase>,
  pub splash_hide_cwd: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ActivityGroup {
  #[default]
  Subagents,
  Heartbeats,
  Bash,
  Factory,
  Workflow,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActivityDirection {
  Prev,
  Next,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ActivityDock {
  pub subagents_running_direct: usize,
  pub subagents_running_nested: usize,
  pub subagents_queued: usize,
  pub pending_child_reports: usize,
  pub heartbeats: usize,
  pub heartbeats_paused: usize,
  pub bash_running: usize,
  pub jobs_running: usize,
  pub factory_runs: usize,
  pub factory_group: bool,
  pub workflow_runs: usize,
  pub workflow_group: bool,
  pub loop_label: Option<crate::status::loop_surface::LoopLabel>,
  pub selected: ActivityGroup,
  pub focused: bool,
}

impl ActivityDock {
  #[must_use]
  pub fn groups(&self) -> Vec<ActivityGroup> {
    let mut groups = vec![
      ActivityGroup::Subagents,
      ActivityGroup::Heartbeats,
      ActivityGroup::Bash,
    ];
    if self.factory_group {
      groups.push(ActivityGroup::Factory);
    }
    if self.workflow_group {
      groups.push(ActivityGroup::Workflow);
    }
    groups
  }

  #[must_use]
  pub fn step(&self, current: ActivityGroup, direction: ActivityDirection) -> ActivityGroup {
    let groups = self.groups();
    let len = groups.len();
    let position = groups
      .iter()
      .position(|group| *group == current)
      .unwrap_or(0);
    let neighbor = match direction {
      ActivityDirection::Prev => position + len - 1,
      ActivityDirection::Next => position + 1,
    };
    groups[neighbor % len]
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ContextUsage {
  pub tokens: u64,
  pub context_window: u64,
}

impl ContextUsage {
  #[must_use]
  pub fn from_wire(usage: &Value) -> Option<Self> {
    let tokens = usage.get("tokens").and_then(Value::as_u64)?;
    let context_window = usage.get("contextWindow").and_then(Value::as_u64)?;
    Some(Self {
      tokens,
      context_window,
    })
  }

  #[must_use]
  pub fn percent(&self) -> f64 {
    if self.context_window == 0 {
      0.0
    } else {
      (self.tokens as f64 / self.context_window as f64) * 100.0
    }
  }
}

#[must_use]
pub fn format_token_count(count: u64) -> String {
  if count < 1_000 {
    return count.to_string();
  }
  if count < 10_000 {
    return format!("{:.1}k", count as f64 / 1_000.0);
  }
  if count < 1_000_000 {
    return format!("{}k", (count as f64 / 1_000.0).round() as u64);
  }
  if count < 10_000_000 {
    return format!("{:.1}M", count as f64 / 1_000_000.0);
  }
  format!("{}M", (count as f64 / 1_000_000.0).round() as u64)
}

#[must_use]
pub fn format_splash_cwd(cwd: &str, home: Option<&str>) -> String {
  let Some(home) = home else {
    return cwd.replace('\\', "/");
  };
  let home = home.replace('\\', "/");
  let normalized = cwd.replace('\\', "/");
  if home.is_empty() {
    return normalized;
  }
  if normalized == home {
    return "~".to_string();
  }
  if let Some(rest) = normalized.strip_prefix(&format!("{home}/")) {
    return format!("~/{rest}");
  }
  normalized
}

pub fn truncate_path_middle(value: &str, width: usize) -> String {
  if str_width(value) <= width {
    return value.to_string();
  }
  if width <= 1 {
    return truncate_to_width(value, width, "");
  }
  let normalized = value.replace('\\', "/");
  let prefix = if normalized.starts_with("~/") {
    "~/"
  } else if normalized.starts_with('/') {
    "/"
  } else {
    ""
  };
  let body = normalized[prefix.len()..].to_string();
  let mut parts: Vec<&str> = body.split('/').filter(|part| !part.is_empty()).collect();
  let last = parts.pop().unwrap_or_default().to_string();
  let previous = parts.pop().map(str::to_string);
  let suffix = previous
    .map(|previous| format!("{previous}/{last}"))
    .unwrap_or(last);
  let candidate = format!("{prefix}{}/{suffix}", crate::render::glyphs::ELLIPSIS);
  if str_width(&candidate) <= width {
    return candidate;
  }
  truncate_to_width(&candidate, width, crate::render::glyphs::ELLIPSIS)
}

#[must_use]
pub fn render_splash(state: &ChromeState, theme: &Theme, width: usize) -> Vec<Line> {
  let safe_width = width.max(1);
  let padding_x = usize::from(safe_width > 1);
  let meta_width = safe_width.saturating_sub(padding_x * 2).max(1);

  let text = theme.fg_style(ThemeColor::Text);
  let muted = theme.fg_style(ThemeColor::Muted);
  let dim = theme.fg_style(ThemeColor::Dim);
  let title = "eukhe";
  let version = format!("v{}", state.version);
  let mut meta_lines: Vec<Line> = Vec::new();
  if str_width(&format!("{title} {version}")) <= meta_width {
    meta_lines.push(vec![
      Span::styled(title.to_string(), text),
      Span::styled(" ".to_string(), Style::default()),
      Span::styled(version, muted),
    ]);
  } else {
    meta_lines.push(vec![Span::styled(title.to_string(), text)]);
    meta_lines.push(vec![Span::styled(version, muted)]);
  }
  for (label_text, value_text) in &state.extra_metadata {
    let label = format!("{label_text} ");
    let value = truncate_to_width(
      value_text,
      meta_width.saturating_sub(str_width(&label)).max(1),
      "",
    );
    meta_lines.push(vec![Span::styled(label, dim), Span::styled(value, muted)]);
  }
  if let Some(model_id) = &state.model_id {
    let label = "model ";
    let value = truncate_to_width(
      model_id,
      meta_width.saturating_sub(str_width(label)).max(1),
      "",
    );
    meta_lines.push(vec![
      Span::styled(label.to_string(), dim),
      Span::styled(value, muted),
    ]);
  }
  if !state.splash_hide_cwd {
    let cwd_label = "cwd ";
    let home = eukhe_platform::home_dir().map(|home| home.to_string_lossy().into_owned());
    let cwd = truncate_path_middle(
      &format_splash_cwd(&state.cwd, home.as_deref()),
      meta_width.saturating_sub(str_width(cwd_label)).max(1),
    );
    meta_lines.push(vec![
      Span::styled(cwd_label.to_string(), dim),
      Span::styled(cwd, muted),
    ]);
  }

  let mut lines: Vec<Line> = vec![Vec::new()];
  let pad = if padding_x > 0 { " " } else { "" };
  for meta_line in meta_lines {
    let mut spans: Line = Vec::with_capacity(meta_line.len() + 2);
    spans.push(Span::styled(pad.to_string(), Style::default()));
    spans.extend(meta_line);
    let used = crate::render::width::line_width(&spans);
    spans.push(Span::styled(
      " ".repeat(safe_width.saturating_sub(used + padding_x)),
      Style::default(),
    ));
    lines.push(spans);
  }
  lines.push(Vec::new());
  lines
}

pub(crate) fn tray_thinking_suffix(state: &Value) -> Option<String> {
  let reasoning = state
    .get("model")
    .and_then(|model| model.get("reasoning"))
    .and_then(Value::as_bool)
    .unwrap_or(false);
  if !reasoning {
    return None;
  }
  state
    .get("thinkingLevel")
    .and_then(Value::as_str)
    .and_then(eukhe_types::ai::ModelThinkingLevel::parse)
    .map(|level| level.wire_name().to_string())
}

pub(crate) fn truncate_spans_to_width(spans: &[crate::Span], width: usize) -> Vec<crate::Span> {
  let mut out: Vec<crate::Span> = Vec::new();
  let mut remaining = width;
  for (index, span) in spans.iter().enumerate() {
    if remaining == 0 {
      if content_follows(spans, index) {
        land_marker(&mut out, width);
      }
      break;
    }
    let mut text = String::new();
    let mut consumed = 0usize;
    for ch in span.content.chars() {
      let char_width = crate::render::width::char_width(ch);
      if consumed + char_width > remaining {
        break;
      }
      text.push(ch);
      consumed += char_width;
    }
    if text.is_empty() {
      if content_follows(spans, index) {
        land_marker(&mut out, width);
      }
      break;
    }
    if consumed < str_width(&span.content) {
      let ellipsis = str_width(crate::render::glyphs::ELLIPSIS);
      while consumed + ellipsis > remaining {
        if let Some(dropped) = text.pop() {
          consumed -= crate::render::width::char_width(dropped);
        } else {
          break;
        }
      }
      if consumed + ellipsis > remaining {
        land_marker(&mut out, width);
        break;
      }
      text.push_str(crate::render::glyphs::ELLIPSIS);
      let mut piece = span.clone();
      piece.content = text;
      out.push(piece);
      break;
    }
    let mut piece = span.clone();
    piece.content = text;
    out.push(piece);
    remaining -= consumed;
  }
  out
}

fn content_follows(spans: &[crate::Span], index: usize) -> bool {
  spans[index..].iter().any(|span| !span.content.is_empty())
}

fn land_marker(out: &mut Vec<crate::Span>, width: usize) {
  let ellipsis = str_width(crate::render::glyphs::ELLIPSIS);
  let row_width = |out: &Vec<crate::Span>| {
    out
      .iter()
      .map(|piece| crate::render::width::str_width(&piece.content))
      .sum::<usize>()
  };
  while row_width(out) + ellipsis > width {
    match out.last_mut() {
      Some(piece) => {
        if piece.content.pop().is_none() {
          out.pop();
        }
      }
      None => break,
    }
  }
  if let Some(piece) = out.last_mut() {
    piece.content.push_str(crate::render::glyphs::ELLIPSIS);
  } else {
    {
      if ellipsis <= width {
        out.push(crate::Span::raw(crate::render::glyphs::ELLIPSIS));
      }
    }
  }
}

#[must_use]
pub fn render_speed_footer(text: &str, theme: &Theme, width: usize) -> Line {
  let dim = theme.fg_style(ThemeColor::Dim);
  let text = truncate_to_width(text, width, "");
  vec![Span::styled(text, dim)]
}

#[cfg(test)]
mod tests;
