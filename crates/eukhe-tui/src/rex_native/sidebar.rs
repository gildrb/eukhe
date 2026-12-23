//! The native Rex sidebar: the session's live context window, model,
//! budget and activity, drawn in its own Rex split pane.

use crate::chrome::{format_token_count, ActivityDock, ChromeState};
use crate::style::Modifier;
use crate::theme::{Theme, ThemeColor};
use crate::view::AgentView;
use crate::width::{pad_line, truncate_line};
use crate::{Line, Span};

const BAR_WIDTH: usize = 20;

fn subheading(theme: &Theme, text: &str) -> Line {
  vec![Span::styled(
    text.to_string(),
    theme
      .fg_style(ThemeColor::Accent)
      .add_modifier(Modifier::BOLD),
  )]
}

fn row(theme: &Theme, color: ThemeColor, text: impl Into<String>) -> Line {
  vec![Span::styled(text.into(), theme.fg_style(color))]
}

fn context_rows(chrome: &ChromeState, theme: &Theme) -> Vec<Line> {
  let Some(context) = chrome.context else {
    return vec![row(theme, ThemeColor::Dim, "no context usage yet")];
  };
  let percent = context.percent();
  let filled = ((percent.clamp(0.0, 100.0) / 100.0) * BAR_WIDTH as f64).round() as usize;
  let tone = match percent {
    ..50.0 => ThemeColor::Success,
    50.0..75.0 => ThemeColor::Warning,
    75.0..90.0 => ThemeColor::ContextHigh,
    _ => ThemeColor::Error,
  };
  let bar = format!(
    "{}{}",
    "█".repeat(filled),
    "░".repeat(BAR_WIDTH.saturating_sub(filled))
  );
  let window = if context.context_window == 0 {
    "?".to_string()
  } else {
    format_token_count(context.context_window)
  };
  vec![
    vec![
      Span::styled(bar, theme.fg_style(tone)),
      Span::raw(" "),
      Span::styled(format!("{percent:.1}%"), theme.fg_style(tone)),
    ],
    row(
      theme,
      ThemeColor::Muted,
      format!("{} / {window} tokens", format_token_count(context.tokens)),
    ),
  ]
}

fn budget_rows(chrome: &ChromeState, theme: &Theme) -> Vec<Line> {
  let mut rows = Vec::new();
  if let Some(cost) = chrome.cost_usd.filter(|cost| *cost > 0.0) {
    rows.push(row(theme, ThemeColor::Muted, format!("cost ${cost:.2}")));
  }
  if let Some(budget) = &chrome.budget {
    rows.push(row(
      theme,
      ThemeColor::Muted,
      crate::budget_text::status_text(budget, crate::budget_text::now_ms()),
    ));
  }
  if chrome.limits_on {
    rows.push(row(theme, ThemeColor::Muted, "limits on"));
  }
  if let Some(hit) = chrome.cache_hit {
    rows.push(row(theme, ThemeColor::Muted, format!("cache {hit}%")));
  }
  if let Some(memory) = &chrome.memory {
    rows.push(row(theme, ThemeColor::Muted, memory.text()));
  }
  rows
}

fn activity_rows(activity: &ActivityDock, theme: &Theme) -> Vec<Line> {
  let mut rows = Vec::new();
  if let Some(label) = &activity.loop_label {
    let tone = if label.paused {
      ThemeColor::Warning
    } else {
      ThemeColor::Muted
    };
    rows.push(row(theme, tone, label.text.clone()));
  }
  let running = activity.subagents_running_direct + activity.subagents_running_nested;
  let mut counts = Vec::new();
  if running > 0 {
    counts.push(format!("{running} subagents"));
  }
  if activity.subagents_queued > 0 {
    counts.push(format!("{} queued", activity.subagents_queued));
  }
  if activity.bash_running > 0 {
    counts.push(format!("{} shells", activity.bash_running));
  }
  if activity.jobs_running > 0 {
    counts.push(format!("{} jobs", activity.jobs_running));
  }
  if activity.heartbeats > 0 {
    counts.push(format!("{} heartbeats", activity.heartbeats));
  }
  if activity.workflow_group && activity.workflow_runs > 0 {
    counts.push(format!("{} workflows", activity.workflow_runs));
  }
  if activity.factory_group && activity.factory_runs > 0 {
    counts.push(format!("{} factory runs", activity.factory_runs));
  }
  if counts.is_empty() {
    rows.push(row(theme, ThemeColor::Dim, "idle"));
  } else {
    rows.push(row(theme, ThemeColor::Success, counts.join(" | ")));
  }
  rows
}

/// The sidebar rows at `width` columns, at most `height` rows.
pub fn render(view: &AgentView, width: usize, height: usize) -> Vec<Line> {
  if width == 0 || height == 0 {
    return Vec::new();
  }
  let theme = &view.theme;
  let chrome = &view.chrome;
  let mut rows: Vec<Line> = Vec::new();
  rows.push(vec![Span::styled(
    "Eukhe",
    theme
      .fg_style(ThemeColor::Text)
      .add_modifier(Modifier::BOLD),
  )]);
  if let Some(name) = chrome
    .session_name
    .as_deref()
    .map(str::trim)
    .filter(|name| !name.is_empty())
  {
    rows.push(row(theme, ThemeColor::Text, name));
  }
  let model = match (&chrome.model_provider, &chrome.model_id) {
    (Some(provider), Some(id)) if !id.starts_with(&format!("{provider}/")) => {
      Some(format!("{provider}/{id}"))
    }
    (_, Some(id)) => Some(id.clone()),
    _ => None,
  };
  if let Some(model) = model {
    let mut text = model;
    if let Some(suffix) = &chrome.thinking_suffix {
      use std::fmt::Write as _;
      let _ = write!(text, " ({suffix})");
    }
    rows.push(row(theme, ThemeColor::Muted, text));
  }
  if !chrome.cwd.is_empty() {
    rows.push(row(theme, ThemeColor::Dim, chrome.cwd.clone()));
  }
  rows.push(Vec::new());
  rows.push(subheading(theme, "Context window"));
  rows.extend(context_rows(chrome, theme));
  let budget = budget_rows(chrome, theme);
  if !budget.is_empty() {
    rows.push(Vec::new());
    rows.push(subheading(theme, "Budget"));
    rows.extend(budget);
  }
  rows.push(Vec::new());
  rows.push(subheading(theme, "Activity"));
  if let Some(activity) = &chrome.activity {
    rows.extend(activity_rows(activity, theme));
  } else {
    rows.push(row(theme, ThemeColor::Dim, "no session"));
  }
  if let Some(branch) = chrome.git.as_ref().and_then(|git| git.branch.as_ref()) {
    rows.push(Vec::new());
    rows.push(subheading(theme, "Git"));
    rows.push(row(theme, ThemeColor::Muted, format!("@ {branch}")));
  }
  if let Some(speed) = &chrome.speed_text {
    rows.push(Vec::new());
    rows.push(row(theme, ThemeColor::Dim, speed.clone()));
  }
  rows.truncate(height);
  rows
    .into_iter()
    .map(|line| pad_line(truncate_line(&line, width, ""), width))
    .collect()
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::theme::ColorMode;

  #[test]
  fn sidebar_fits_its_columns_and_rows() {
    let mut view = AgentView::new(Theme::builtin(
      eukhe_theme::DEFAULT_THEME_NAME,
      ColorMode::TrueColor,
    ));
    view.chrome.model_provider = Some("anthropic".to_string());
    view.chrome.model_id = Some("claude-sonnet".to_string());
    view.chrome.session_name = Some("work".to_string());
    view.chrome.context = Some(crate::chrome::ContextUsage {
      tokens: 80_000,
      context_window: 200_000,
    });
    view.chrome.activity = Some(ActivityDock::default());
    for (width, height) in [(1usize, 1usize), (30, 20), (80, 60)] {
      let rows = render(&view, width, height);
      assert!(rows.len() <= height);
      for line in &rows {
        assert!(crate::width::line_width(line) <= width);
      }
    }
    let rows = render(&view, 30, 20);
    let text: String = rows
      .iter()
      .flat_map(|line| line.iter().map(|span| span.content.as_str()))
      .collect();
    assert!(text.contains("Context window"));
    assert!(text.contains("40.0%"));
  }
}
