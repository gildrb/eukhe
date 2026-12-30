use std::fmt::Write as _;

use serde_json::Value;

use super::{dim, grouped, js_to_fixed, raw_span, ClientLine, ClientSpan};
use crate::preferences::theme::ThemeColor;
use crate::render::width::{char_width, str_width};
const CONTEXT_BAR_WIDTH: usize = 10;
const MIN_LABEL_WIDTH: usize = 16;
const CONTEXT_ROW_BUDGET: usize = 10;

fn js_tenth(value: f64) -> String {
  let tenth = (value * 10.0).round() / 10.0;
  if tenth.fract() == 0.0 {
    format!("{}", tenth as u64)
  } else {
    format!("{tenth:.1}")
  }
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct UsageTotals {
  input: u64,
  output: u64,
  cache_read: u64,
  cache_write: u64,
  cost_total: f64,
}

impl UsageTotals {
  fn spent_tokens(&self) -> u64 {
    self.input + self.output + self.cache_read + self.cache_write
  }

  fn add_fold(&mut self, other: &UsageTotals) {
    self.input += other.input;
    self.output += other.output;
    self.cache_read += other.cache_read;
    self.cache_write += other.cache_write;
    self.cost_total += other.cost_total;
  }

  fn parse(usage: &Value) -> Self {
    let count = |field: &str| usage.get(field).and_then(Value::as_u64).unwrap_or_default();
    Self {
      input: count("input"),
      output: count("output"),
      cache_read: count("cacheRead"),
      cache_write: count("cacheWrite"),
      cost_total: 0.0
        + usage
          .get("cost")
          .and_then(|cost| cost.get("total"))
          .and_then(Value::as_f64)
          .unwrap_or_default(),
    }
  }
}

fn format_cost(cost: f64) -> String {
  format!("${}", js_to_fixed(cost, 2))
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum ContextUsageSnapshot {
  Unknown,
  Known {
    tokens: u64,
    context_window: u64,
    percent: f64,
  },
}

impl ContextUsageSnapshot {
  fn parse(usage: &Value) -> Self {
    let tokens = usage.get("tokens").and_then(Value::as_u64);
    let percent = usage.get("percent").and_then(Value::as_f64);
    let (Some(tokens), Some(percent)) = (tokens, percent) else {
      return Self::Unknown;
    };
    Self::Known {
      tokens,
      percent,
      context_window: usage
        .get("contextWindow")
        .and_then(Value::as_u64)
        .unwrap_or_default(),
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Model<'a> {
  provider: &'a str,
  id: &'a str,
}

impl<'a> Model<'a> {
  fn parse(value: &'a Value) -> Option<Self> {
    Some(Self {
      provider: value.get("provider").and_then(Value::as_str)?,
      id: value.get("id").and_then(Value::as_str)?,
    })
  }

  fn bare_id(self) -> &'a str {
    self.id.rsplit('/').next().unwrap_or(self.id)
  }
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct ModelUsage<'a> {
  model: Model<'a>,
  totals: UsageTotals,
}

#[derive(Debug, Clone, PartialEq)]
struct ContextNode<'a> {
  id: &'a str,
  label: &'a str,
  status: &'a str,
  model: Option<Model<'a>>,
  own_usage: UsageTotals,
  own_usage_by_model: Vec<ModelUsage<'a>>,
  context_usage: Option<ContextUsageSnapshot>,
  children: Vec<ContextNode<'a>>,
}

fn parse_context_node(value: &Value) -> ContextNode<'_> {
  let text = |field: &str| value.get(field).and_then(Value::as_str).unwrap_or_default();
  ContextNode {
    id: text("id"),
    label: text("label"),
    status: text("status"),
    model: value.get("model").and_then(Model::parse),
    own_usage: value.get("ownUsage").map_or_default(UsageTotals::parse),
    own_usage_by_model: value
      .get("ownUsageByModel")
      .and_then(Value::as_array)
      .map_or_default(|buckets| {
        buckets
          .iter()
          .filter_map(|bucket| {
            Some(ModelUsage {
              model: Model::parse(bucket)?,
              totals: UsageTotals::parse(bucket.get("ownUsage")?),
            })
          })
          .collect()
      }),
    context_usage: value.get("contextUsage").map(ContextUsageSnapshot::parse),
    children: value
      .get("children")
      .and_then(Value::as_array)
      .map_or_default(|children| children.iter().map(parse_context_node).collect()),
  }
}

struct TreeRow<'a> {
  node: &'a ContextNode<'a>,
  prefix: String,
}

fn flatten_tree<'a>(root: &'a ContextNode<'a>) -> Vec<TreeRow<'a>> {
  let mut rows = vec![TreeRow {
    node: root,
    prefix: String::new(),
  }];
  walk_tree(&root.children, "", &mut rows);
  rows
}

fn walk_tree<'a>(children: &'a [ContextNode<'a>], ancestors: &str, rows: &mut Vec<TreeRow<'a>>) {
  for (index, child) in children.iter().enumerate() {
    let (branch, continuation) = if index + 1 == children.len() {
      (
        crate::render::glyphs::TREE_LAST,
        crate::render::glyphs::TREE_SPACE,
      )
    } else {
      (
        crate::render::glyphs::TREE_MID,
        crate::render::glyphs::TREE_PIPE,
      )
    };
    rows.push(TreeRow {
      node: child,
      prefix: format!("{ancestors}{branch}"),
    });
    walk_tree(&child.children, &format!("{ancestors}{continuation}"), rows);
  }
}

fn status_icon(status: &str) -> (&'static str, ThemeColor) {
  match status {
    "active" => (crate::render::glyphs::DOT_ON, ThemeColor::Accent),
    "running" => (crate::render::glyphs::RIGHT, ThemeColor::Accent),
    "done" => (crate::render::glyphs::OK, ThemeColor::Success),
    "error" | "cancelled" => (crate::render::glyphs::FAIL, ThemeColor::Error),
    _ => (crate::render::glyphs::DOT_OFF, ThemeColor::Dim),
  }
}

fn pad_end(text: &str, width: usize) -> String {
  let used = str_width(text);
  format!("{text}{}", " ".repeat(width.saturating_sub(used)))
}

fn pad_start(text: &str, width: usize) -> String {
  let used = str_width(text);
  format!("{}{text}", " ".repeat(width.saturating_sub(used)))
}

pub(super) fn truncate_plain(text: &str, max_width: usize) -> String {
  if max_width == 0 {
    return String::new();
  }
  if str_width(text) <= max_width {
    return text.to_string();
  }
  let ellipsis = crate::render::glyphs::ELLIPSIS;
  let ellipsis_width = str_width(ellipsis);
  let (source, suffix, available) = if ellipsis_width >= max_width {
    (ellipsis, "", max_width)
  } else {
    (text, ellipsis, max_width - ellipsis_width)
  };
  let mut out = String::new();
  for c in source.chars() {
    if str_width(&out) + char_width(c) > available {
      break;
    }
    out.push(c);
  }
  out.push_str(suffix);
  out
}

fn context_column(usage: Option<ContextUsageSnapshot>, with_bar: bool) -> Vec<ClientSpan> {
  let Some(usage) = usage else {
    return vec![dim("-")];
  };
  let ContextUsageSnapshot::Known {
    tokens,
    percent,
    context_window,
  } = usage
  else {
    return vec![dim("unknown after compaction")];
  };
  let percent = percent.round();
  let detail = format!(
    "{}/{}",
    crate::status::chrome::format_token_count(tokens),
    crate::status::chrome::format_token_count(context_window)
  );
  let text = vec![raw_span(format!("{percent}% ")), dim(format!("({detail})"))];
  if !with_bar {
    return text;
  }
  let filled = ((percent / 100.0) * CONTEXT_BAR_WIDTH as f64)
    .round()
    .clamp(0.0, CONTEXT_BAR_WIDTH as f64) as usize;
  let bar_color = if percent >= 80.0 {
    ThemeColor::Warning
  } else {
    ThemeColor::Accent
  };
  let mut row = vec![
    ClientSpan::colored(crate::render::glyphs::METER_ON.repeat(filled), bar_color),
    dim(crate::render::glyphs::METER_OFF.repeat(CONTEXT_BAR_WIDTH - filled)),
    raw_span(" "),
  ];
  row.extend(text);
  row
}

fn sum_own_usage(node: &ContextNode, total: &mut UsageTotals) {
  total.add_fold(&node.own_usage);
  for child in &node.children {
    sum_own_usage(child, total);
  }
}

fn sum_own_usage_by_model<'a>(node: &ContextNode<'a>, total: &mut Vec<ModelUsage<'a>>) {
  for bucket in &node.own_usage_by_model {
    if let Some(existing) = total
      .iter_mut()
      .find(|existing| existing.model == bucket.model)
    {
      existing.totals.add_fold(&bucket.totals);
    } else {
      total.push(*bucket);
    }
  }
  for child in &node.children {
    sum_own_usage_by_model(child, total);
  }
}

fn tree_own_usage_by_model<'a>(root: &ContextNode<'a>) -> Option<Vec<ModelUsage<'a>>> {
  fn billed(node: &ContextNode) -> bool {
    node.own_usage.spent_tokens() > 0 || node.own_usage.cost_total > 0.0
  }
  fn covers(node: &ContextNode) -> bool {
    (!billed(node) || !node.own_usage_by_model.is_empty()) && node.children.iter().all(covers)
  }
  if !covers(root) {
    return None;
  }
  let mut total = Vec::new();
  sum_own_usage_by_model(root, &mut total);
  Some(total)
}

struct HiddenAgents {
  label: String,
  tokens: String,
  cost: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContextTreeScope {
  Collapsed,
  EveryAgent,
}

pub fn context_tree_rows(tree: &Value, width: usize, scope: ContextTreeScope) -> Vec<ClientLine> {
  let root = parse_context_node(tree);
  let mut rows = flatten_tree(&root);
  let agent_count = rows.len();

  let mut summary: Option<HiddenAgents> = None;
  if scope == ContextTreeScope::Collapsed && rows.len() > CONTEXT_ROW_BUDGET {
    rows.sort_by(|left, right| {
      right
        .node
        .own_usage
        .spent_tokens()
        .cmp(&left.node.own_usage.spent_tokens())
        .then_with(|| {
          right
            .node
            .own_usage
            .cost_total
            .total_cmp(&left.node.own_usage.cost_total)
        })
    });
    let hidden_count = rows.len() - CONTEXT_ROW_BUDGET;
    let mut hidden_total = UsageTotals::default();
    for row in &rows[CONTEXT_ROW_BUDGET..] {
      hidden_total.add_fold(&row.node.own_usage);
    }
    let noun = crate::transcript::memory_block::plural_word(hidden_count as u64, "agent", "agents");
    summary = Some(HiddenAgents {
      label: format!("{hidden_count} more {noun}"),
      tokens: crate::status::chrome::format_token_count(hidden_total.spent_tokens()),
      cost: format_cost(hidden_total.cost_total),
    });
    rows.truncate(CONTEXT_ROW_BUDGET);
  }

  let token_cells: Vec<String> = rows
    .iter()
    .map(|row| crate::status::chrome::format_token_count(row.node.own_usage.spent_tokens()))
    .collect();
  let cost_cells: Vec<String> = rows
    .iter()
    .map(|row| format_cost(row.node.own_usage.cost_total))
    .collect();
  let token_width = token_cells
    .iter()
    .map(String::len)
    .chain(["tokens".len()])
    .chain(summary.iter().map(|hidden| hidden.tokens.len()))
    .max()
    .unwrap_or_default();
  let cost_width = cost_cells
    .iter()
    .map(String::len)
    .chain(["cost".len()])
    .chain(summary.iter().map(|hidden| hidden.cost.len()))
    .max()
    .unwrap_or_default();
  let model_width = rows
    .iter()
    .filter_map(|row| row.node.model)
    .map(|model| str_width(model.bare_id()))
    .max()
    .map(|width| width.max("model".len()));
  let max_label = rows
    .iter()
    .map(|row| row.prefix.chars().count() + 2 + str_width(row.node.label))
    .chain(summary.iter().map(|hidden| 2 + str_width(&hidden.label)))
    .max()
    .unwrap_or_default();
  let label_width = MIN_LABEL_WIDTH.max(
    max_label.min(
      width
        .saturating_sub(token_width)
        .saturating_sub(cost_width)
        .saturating_sub(model_width.map_or(0, |width| width + 2))
        .saturating_sub(28),
    ),
  );

  let mut lines: Vec<ClientLine> = vec![vec![raw_span("Context")], vec![]];
  if let Some(Model { provider, id }) = root.model {
    lines.push(vec![dim("Model:"), raw_span(format!(" {provider}/{id}"))]);
    lines.push(vec![]);
  }
  let mut header = format!("  {}", pad_end("agent", label_width));
  if let Some(model_width) = model_width {
    let _ = write!(header, "  {}", pad_end("model", model_width));
  }
  let _ = write!(
    header,
    "  {}  {}  context",
    pad_start("tokens", token_width),
    pad_start("cost", cost_width)
  );
  lines.push(vec![dim(header)]);
  let spend_row =
    |mut spans: ClientLine, model: Option<Model<'_>>, tokens: ClientSpan, cost: String| {
      let label_used: usize = spans.iter().map(|span| str_width(&span.text)).sum();
      spans.push(raw_span(format!(
        "{}  ",
        " ".repeat((label_width + 2).saturating_sub(label_used))
      )));
      if let Some(model_width) = model_width {
        spans.push(dim(pad_end(model.map_or("-", Model::bare_id), model_width)));
        spans.push(raw_span("  "));
      }
      spans.push(tokens);
      spans.push(raw_span("  "));
      spans.push(raw_span(
        " ".repeat(cost_width.saturating_sub(str_width(&cost))),
      ));
      spans.push(dim(cost));
      spans.push(raw_span("  "));
      spans
    };
  for ((row, tokens), cost) in rows.into_iter().zip(token_cells).zip(cost_cells) {
    let label_space = label_width
      .saturating_sub(row.prefix.chars().count())
      .saturating_sub(2)
      .max(1);
    let label = truncate_plain(row.node.label, label_space);
    let (icon, icon_color) = status_icon(row.node.status);
    let label_spans = vec![
      dim(row.prefix),
      ClientSpan::colored(icon, icon_color),
      raw_span(format!(" {label}")),
    ];
    let mut spans = spend_row(
      label_spans,
      row.node.model,
      raw_span(pad_start(&tokens, token_width)),
      cost,
    );
    spans.extend(context_column(
      row.node.context_usage,
      row.node.id == "root",
    ));
    lines.push(spans);
  }

  if let Some(hidden) = summary {
    let label_space = label_width.saturating_sub(2).max(1);
    let label = truncate_plain(&hidden.label, label_space);
    let mut spans = spend_row(
      vec![dim("..."), dim(format!(" {label}"))],
      None,
      dim(pad_start(&hidden.tokens, token_width)),
      hidden.cost,
    );
    spans.push(dim("-"));
    lines.push(spans);
    lines.push(vec![dim("Use /context all to show every agent.")]);
  }

  let mut totals = UsageTotals::default();
  sum_own_usage(&root, &mut totals);
  let mut total_line = vec![
    dim("Total:"),
    raw_span(format!(
      " {} tokens ",
      crate::status::chrome::format_token_count(totals.spent_tokens())
    )),
    dim("-"),
    raw_span(format!(" {}", format_cost(totals.cost_total))),
  ];
  if agent_count > 1 {
    total_line.push(dim(format!(" across {agent_count} agents")));
  }
  lines.push(vec![]);
  lines.push(total_line);

  lines.push(vec![]);
  lines.push(vec![raw_span("Tokens")]);
  for (label, value) in [("Input:", totals.input), ("Output:", totals.output)] {
    lines.push(vec![dim(label), raw_span(format!(" {}", grouped(value)))]);
  }
  for (label, value) in [
    ("Cache Read:", totals.cache_read),
    ("Cache Write:", totals.cache_write),
  ] {
    if value > 0 {
      lines.push(vec![dim(label), raw_span(format!(" {}", grouped(value)))]);
    }
  }
  lines.push(vec![
    dim("Total:"),
    raw_span(format!(" {}", grouped(totals.spent_tokens()))),
  ]);

  if totals.cost_total > 0.0 {
    lines.push(vec![]);
    lines.push(vec![raw_span("Cost")]);
    lines.push(vec![
      dim("Total:"),
      raw_span(format!(" ${}", js_to_fixed(totals.cost_total, 4))),
    ]);
    let by_model = tree_own_usage_by_model(&root);
    if let Some(mut by_model) = by_model.filter(|by_model| by_model.len() > 1) {
      by_model.sort_by(|a, b| {
        b.totals
          .cost_total
          .total_cmp(&a.totals.cost_total)
          .then_with(|| a.model.cmp(&b.model))
      });
      for bucket in &by_model {
        lines.push(vec![
          dim(format!("{}/{}:", bucket.model.provider, bucket.model.id)),
          raw_span(format!(" ${}", js_to_fixed(bucket.totals.cost_total, 4))),
        ]);
      }
    }
  }

  if let Some(root_context) = root.context_usage {
    lines.push(vec![]);
    lines.push(vec![raw_span("Context")]);
    let current = match root_context {
      ContextUsageSnapshot::Known {
        tokens,
        percent,
        context_window,
      } => format!(
        " {} / {} ({}%)",
        grouped(tokens),
        grouped(context_window),
        js_tenth(percent)
      ),
      ContextUsageSnapshot::Unknown => " unknown after compaction".to_string(),
    };
    lines.push(vec![dim("Current:"), raw_span(current)]);
  }

  lines
}
