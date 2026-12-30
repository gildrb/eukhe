use crate::preferences::theme::{Theme, ThemeColor};
use crate::render::width::line_width;
use crate::status::chrome::{ActivityDock, ActivityGroup, ChromeState};
use crate::status::git_placement::GitPlacement;
use crate::transcript::chat::Detail;
use crate::{Line, Span};
use eukhe_types::acceptance::{AcceptanceLabel, AcceptanceState, CheckVerdict};
use eukhe_types::budget::BudgetPhase;

#[cfg(test)]
mod tests;

const PATH_MAX_WIDTH: usize = 35;

const SPEED_MIN_WIDTH: usize = 12;

const TITLE_MIN_WIDTH: usize = 8;

#[must_use]
pub fn render_status_line(
  state: &ChromeState,
  detail: Detail,
  theme: &Theme,
  width: usize,
) -> Line {
  let home = eukhe_platform::home_dir().map(|home| home.to_string_lossy().into_owned());
  let temp = std::env::temp_dir().to_string_lossy().into_owned();
  let roots = PathRoots {
    home: home.as_deref(),
    temp: &temp,
  };
  let mut segments: Vec<Line> = Vec::new();
  match state.dictation {
    Some(crate::input::dictation::Phase::Recording) => segments.push(vec![
      theme.fg(ThemeColor::Error, "[REC] recording, esc cancels")
    ]),
    Some(crate::input::dictation::Phase::Transcribing) => segments.push(vec![
      theme.fg(ThemeColor::Accent, "[STT] transcribing, esc cancels")
    ]),
    None => {}
  }
  if let Some(hint) = &state.tray_override {
    segments.push(vec![theme.fg(ThemeColor::Muted, hint.clone())]);
  }
  if let Some(model) = model_segment(state, theme) {
    segments.push(model);
  }
  let speed_at = state.speed.as_ref().map(|speed| {
    segments.push(vec![
      theme.fg(ThemeColor::Muted, speed.text(std::time::Instant::now()))
    ]);
    segments.len() - 1
  });
  segments.push(vec![theme.fg(
    ThemeColor::Dim,
    path_label(&state.cwd, state.git.as_ref(), &roots),
  )]);
  if let Some(branch) = state.git.as_ref().and_then(|git| git.branch.as_ref()) {
    segments.push(vec![theme.fg(ThemeColor::Dim, format!("@ {branch}"))]);
  }
  let title_at = state
    .session_name
    .as_deref()
    .map(str::trim)
    .filter(|name| !name.is_empty())
    .map(|name| {
      segments.push(vec![theme.fg(ThemeColor::Dim, name.to_string())]);
      segments.len() - 1
    });
  if let Some(cost) = state.cost_usd.filter(|cost| *cost > 0.0) {
    segments.push(vec![theme.fg(ThemeColor::Dim, format!("${cost:.2}"))]);
  }
  if let Some(hit) = state.cache_hit {
    segments.push(vec![theme.fg(ThemeColor::Dim, format!("cache {hit}%"))]);
  }
  if state.limits_on {
    segments.push(vec![theme.fg(ThemeColor::Dim, "limits on")]);
  }
  if let Some(budget) = &state.budget {
    let tone = match budget.phase {
      BudgetPhase::Working => ThemeColor::Dim,
      BudgetPhase::WrapUp => ThemeColor::Warning,
      BudgetPhase::Exhausted => ThemeColor::Error,
    };
    segments.push(vec![theme.fg(
      tone,
      crate::status::budget_text::status_text(budget, crate::status::budget_text::now_ms()),
    )]);
  }
  if let Some(depth) = state.tray_depth.filter(|depth| *depth > 0) {
    segments.push(vec![theme.fg(ThemeColor::Dim, format!("depth {depth}"))]);
  }
  if let Some(verification) = state.verification {
    segments.push(verification_segment(verification, theme));
  }
  segments.extend(
    state
      .checks
      .iter()
      .map(|check| vec![theme.fg(ThemeColor::Accent, check.clone())]),
  );
  if let Some(memory) = &state.memory {
    segments.push(vec![theme.fg(ThemeColor::Dim, memory.text())]);
  }
  match detail {
    Detail::Overview => {}
    Detail::Details => segments.push(vec![theme.fg(ThemeColor::Dim, "details")]),
    Detail::All => segments.push(vec![theme.fg(ThemeColor::Dim, "expanded")]),
  }
  if let Some(dock) = &state.activity {
    segments.extend(activity_segments(dock, theme));
  }
  let mut right: Line = state
    .context
    .map_or_default(|context| context_segment(context, theme));
  let inner = width.saturating_sub(2);
  if line_width(&right) + 1 > inner {
    right.clear();
  }
  let room = inner.saturating_sub(line_width(&right) + usize::from(!right.is_empty()));
  let separator = theme.fg(ThemeColor::Dim, crate::render::glyphs::SEP);
  fit(
    &mut segments,
    Yielding {
      title: title_at,
      speed: speed_at,
    },
    room,
    line_width(std::slice::from_ref(&separator)),
  );
  let mut left: Line = Vec::new();
  for (index, segment) in segments.into_iter().enumerate() {
    if index > 0 {
      left.push(separator.clone());
    }
    left.extend(segment);
  }
  let left = crate::status::chrome::truncate_spans_to_width(&left, room);
  let mut row: Line = vec![Span::raw(" ")];
  let used = line_width(&left) + line_width(&right);
  row.extend(left);
  if !right.is_empty() {
    row.push(Span::raw(" ".repeat(inner.saturating_sub(used))));
    row.extend(right);
  }
  row
}

#[derive(Clone, Copy)]
struct Yielding {
  title: Option<usize>,
  speed: Option<usize>,
}

fn segments_width(segments: &[Line], separator: usize) -> usize {
  segments
    .iter()
    .map(|segment| line_width(segment))
    .sum::<usize>()
    + separator * segments.len().saturating_sub(1)
}

fn shrink(segments: &mut [Line], index: usize, min: usize, room: usize, separator: usize) {
  let overflow = segments_width(segments, separator).saturating_sub(room);
  let width = line_width(&segments[index]);
  let target = width.saturating_sub(overflow).max(min);
  if target < width {
    segments[index] = crate::status::chrome::truncate_spans_to_width(&segments[index], target);
  }
}

fn fit(segments: &mut Vec<Line>, yielding: Yielding, room: usize, separator: usize) {
  let speed_full = yielding.speed.map(|index| segments[index].clone());
  if let Some(title) = yielding.title {
    shrink(segments, title, TITLE_MIN_WIDTH, room, separator);
  }
  if let Some(speed) = yielding.speed {
    shrink(segments, speed, SPEED_MIN_WIDTH, room, separator);
  }
  if segments_width(segments, separator) <= room {
    return;
  }
  let mut speed = yielding.speed;
  if let Some(title) = yielding.title {
    segments.remove(title);
    speed = speed.map(|index| if index > title { index - 1 } else { index });
  }
  if let (Some(index), Some(full)) = (speed, speed_full) {
    let others = segments_width(segments, separator) - line_width(&segments[index]);
    let spare = room.saturating_sub(others);
    if line_width(&full) <= spare {
      segments[index] = full;
    } else if spare >= SPEED_MIN_WIDTH {
      segments[index] = crate::status::chrome::truncate_spans_to_width(&full, spare);
    } else {
      segments.remove(index);
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Verification {
  pub label: AcceptanceLabel,
  pub checking: bool,
  pub counterexample: bool,
  pub confirmed: usize,
  pub total: usize,
}

impl Verification {
  #[must_use]
  pub fn of(state: &AcceptanceState) -> Option<Self> {
    if state.checks.is_empty() {
      return None;
    }
    let confirmed = state
      .checks
      .iter()
      .filter(|check| {
        check.result.as_ref().is_some_and(|result| {
          result.verdict == CheckVerdict::Confirmed && result.at == state.state
        })
      })
      .count();
    Some(Self {
      label: state.label,
      checking: state.claimed,
      counterexample: state.counterexample().is_some(),
      confirmed,
      total: state.checks.len(),
    })
  }
}

fn verification_segment(verification: Verification, theme: &Theme) -> Line {
  let (tone, label) = if verification.checking {
    (
      ThemeColor::Accent,
      format!("checking{}", crate::render::glyphs::ELLIPSIS),
    )
  } else {
    match verification.label {
      AcceptanceLabel::Verified => (
        ThemeColor::Success,
        format!("{} verified", crate::render::glyphs::OK),
      ),
      AcceptanceLabel::Failed => (
        ThemeColor::Error,
        format!("{} failed", crate::render::glyphs::FAIL),
      ),
      AcceptanceLabel::Unverified => (ThemeColor::Muted, "unverified".to_owned()),
      AcceptanceLabel::ChecksPassedUnconfined => (
        ThemeColor::Success,
        format!(
          "{} {}",
          crate::render::glyphs::OK,
          AcceptanceLabel::ChecksPassedUnconfined.text()
        ),
      ),
      AcceptanceLabel::ChecksPassedNotCertified if verification.counterexample => {
        (ThemeColor::Error, "counterexample found".to_owned())
      }
      AcceptanceLabel::ChecksPassedNotCertified => (
        ThemeColor::Warning,
        AcceptanceLabel::ChecksPassedNotCertified.text().to_owned(),
      ),
    }
  };
  vec![theme.fg(
    tone,
    format!("{label} {}/{}", verification.confirmed, verification.total),
  )]
}

fn model_segment(state: &ChromeState, theme: &Theme) -> Option<Line> {
  let model = state.model_id.as_ref()?;
  let mut text = format!("[M] {model}");
  match state.service_tier.as_deref() {
    Some("priority") => text.push_str(" >>"),
    Some("default") | None => {}
    Some(tier) => {
      text.push(' ');
      text.push_str(tier);
    }
  }
  if let Some(level) = &state.thinking_suffix {
    text.push_str(crate::render::glyphs::SEP);
    text.push_str(&thinking_label(level));
  }
  Some(vec![theme.fg(ThemeColor::Muted, text)])
}

fn thinking_label(level: &str) -> String {
  use eukhe_types::ai::ModelThinkingLevel;
  let Some(parsed) = ModelThinkingLevel::parse(level) else {
    return format!("[{level}]");
  };
  match parsed {
    ModelThinkingLevel::Off => "[ ] off",
    ModelThinkingLevel::Minimal => "[min]",
    ModelThinkingLevel::Low => "[low]",
    ModelThinkingLevel::Medium => "[med]",
    ModelThinkingLevel::High => "[high]",
    ModelThinkingLevel::Xhigh => "[xhi]",
    ModelThinkingLevel::Max => "[max]",
  }
  .to_string()
}

struct PathRoots<'a> {
  home: Option<&'a str>,
  temp: &'a str,
}

fn path_label(cwd: &str, git: Option<&GitPlacement>, roots: &PathRoots) -> String {
  if let Some(worktree) = git.and_then(|git| git.worktree.as_ref()) {
    let label = if git.and_then(|git| git.branch.as_deref()) == Some(worktree.name.as_str()) {
      worktree.project.clone()
    } else {
      format!("{}/{}", worktree.project, worktree.name)
    };
    return format!("[wt] {}", clamp_path(&label));
  }
  let home = roots.home.filter(|home| !home.is_empty());
  let home_tmp = home.map(|home| format!("{home}/tmp"));
  let scratch_roots = [
    Some(roots.temp),
    home_tmp.as_deref(),
    Some("/tmp"),
    Some("/var/tmp"),
  ];
  let scratch = scratch_roots
    .into_iter()
    .flatten()
    .find_map(|root| relative_to(cwd, root));
  let (icon, path) = if let Some(relative) = scratch {
    ("[T]", if relative.is_empty() { cwd } else { relative })
  } else {
    let projects = home.map(|home| format!("{home}/Projects"));
    let work = [projects.as_deref(), Some("/work")]
      .into_iter()
      .flatten()
      .find_map(|root| relative_to(cwd, root).filter(|relative| !relative.is_empty()));
    ("[D]", work.unwrap_or(cwd))
  };
  let path = match home.and_then(|home| relative_to(path, home)) {
    Some("") => "~".to_string(),
    Some(rest) => format!("~/{rest}"),
    None => path.to_string(),
  };
  format!("{icon} {}", clamp_path(&path))
}

fn relative_to<'a>(path: &'a str, root: &str) -> Option<&'a str> {
  let root = root.trim_end_matches('/');
  if root.is_empty() {
    return None;
  }
  let rest = path.strip_prefix(root)?;
  if rest.is_empty() {
    return Some("");
  }
  rest.strip_prefix('/')
}

fn clamp_path(path: &str) -> String {
  let chars = path.chars().count();
  if chars <= PATH_MAX_WIDTH {
    return path.to_string();
  }
  let keep = PATH_MAX_WIDTH - crate::render::glyphs::ELLIPSIS.len();
  let tail: String = path.chars().skip(chars - keep).collect();
  format!("{}{tail}", crate::render::glyphs::ELLIPSIS)
}

fn context_segment(context: crate::status::chrome::ContextUsage, theme: &Theme) -> Line {
  let percent = context.percent();
  let value = if context.context_window == 0 {
    format!("{}/?", format_count(context.tokens))
  } else {
    format!("{percent:.1}%/{}", format_count(context.context_window))
  };
  vec![
    theme.fg(ThemeColor::Text, "ctx: "),
    theme.fg(context_color(context.tokens, context.context_window), value),
  ]
}

const CONTEXT_TONES: [ThemeColor; 4] = [
  ThemeColor::Dim,
  ThemeColor::Warning,
  ThemeColor::ContextHigh,
  ThemeColor::Error,
];

fn context_color(tokens: u64, window: u64) -> ThemeColor {
  CONTEXT_TONES[eukhe_bend::rules::tui_color::band(tokens, window)]
}

pub(crate) fn format_count(count: u64) -> String {
  let (scale, unit) = match count {
    0..1_000 => return count.to_string(),
    1_000..1_000_000 => (1e3, "K"),
    1_000_000..1_000_000_000 => (1e6, "M"),
    1_000_000_000.. => (1e9, "B"),
  };
  let value = count as f64 / scale;
  if value < 10.0 {
    let text = format!("{value:.1}");
    format!("{}{unit}", text.strip_suffix(".0").unwrap_or(&text))
  } else {
    format!("{}{unit}", value.round())
  }
}

fn activity_segments(dock: &ActivityDock, theme: &Theme) -> Vec<Line> {
  let running = dock.subagents_running_direct + dock.subagents_running_nested;
  let color = |count: usize| {
    if count > 0 {
      ThemeColor::Success
    } else {
      ThemeColor::Muted
    }
  };
  let plural = |count: usize, one: &str, many: &str| {
    crate::transcript::memory_block::plural(count as u64, one, many)
  };
  let mut segments = Vec::new();
  if let Some(label) = &dock.loop_label {
    let tone = if label.paused {
      ThemeColor::Warning
    } else {
      ThemeColor::CustomMessageLabel
    };
    segments.push(vec![theme.fg(tone, label.text.clone())]);
  }
  for group in dock.groups() {
    let (live, spans) = match group {
      ActivityGroup::Subagents => {
        let mut spans = vec![theme.fg(color(running), plural(running, "subagent", "subagents"))];
        if dock.subagents_queued > 0 {
          spans.push(theme.fg(ThemeColor::Dim, crate::render::glyphs::SEP));
          spans.push(theme.fg(
            ThemeColor::Warning,
            format!("{} queued", dock.subagents_queued),
          ));
        }
        if dock.pending_child_reports > 0 {
          let reports = plural(dock.pending_child_reports, "report", "reports");
          spans.push(theme.fg(ThemeColor::Dim, crate::render::glyphs::SEP));
          spans.push(theme.fg(ThemeColor::Warning, format!("{reports} pending")));
        }
        (running > 0 || dock.pending_child_reports > 0, spans)
      }
      ActivityGroup::Heartbeats => {
        let mut spans = vec![theme.fg(
          color(dock.heartbeats),
          plural(dock.heartbeats, "heartbeat", "heartbeats"),
        )];
        if dock.heartbeats_paused > 0 {
          spans.push(theme.fg(ThemeColor::Dim, crate::render::glyphs::SEP));
          spans.push(theme.fg(
            ThemeColor::Warning,
            format!("{} paused", dock.heartbeats_paused),
          ));
        }
        (dock.heartbeats > 0, spans)
      }
      ActivityGroup::Bash => {
        let shells = (dock.bash_running > 0 || dock.jobs_running == 0).then(|| {
          theme.fg(
            color(dock.bash_running),
            plural(dock.bash_running, "shell", "shells"),
          )
        });
        let jobs = (dock.jobs_running > 0).then(|| {
          theme.fg(
            ThemeColor::Success,
            plural(dock.jobs_running, "job", "jobs"),
          )
        });
        let spans = match (shells, jobs) {
          (Some(shells), Some(jobs)) => {
            vec![
              shells,
              theme.fg(ThemeColor::Dim, crate::render::glyphs::SEP),
              jobs,
            ]
          }
          (Some(only), None) | (None, Some(only)) => vec![only],
          (None, None) => Vec::new(),
        };
        (dock.bash_running + dock.jobs_running > 0, spans)
      }
      ActivityGroup::Factory => (
        dock.factory_runs > 0,
        vec![theme.fg(
          color(dock.factory_runs),
          format!("{} factory", dock.factory_runs),
        )],
      ),
      ActivityGroup::Workflow => (
        dock.workflow_runs > 0,
        vec![theme.fg(
          color(dock.workflow_runs),
          plural(dock.workflow_runs, "workflow", "workflows"),
        )],
      ),
    };
    if !(live || dock.focused) {
      continue;
    }
    if dock.focused && dock.selected == group {
      let band = theme.selection_row_style();
      segments.push(
        spans
          .into_iter()
          .map(|span| Span::styled(span.content, span.style.patch(band)))
          .collect(),
      );
    } else {
      segments.push(spans);
    }
  }
  segments
}
