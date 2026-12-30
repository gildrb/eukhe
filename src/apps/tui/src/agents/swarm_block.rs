use serde::Deserialize;
use serde_json::Value;

use eukhe_types::daemon::agent_roster::{summary_admission, AgentRosterStatus, ModelAdmission};
use eukhe_types::daemon::agent_tree::TreeRole;

use crate::agents::subagents::{
  descendant_entries_with_depth, entry_status, summary_identity_keys, summary_parent_keys,
  SessionIdentity,
};
use crate::input::autocomplete::CompletionItem;
use crate::preferences::theme::{Theme, ThemeColor};
use crate::render::glyphs::{ARROW, ELLIPSIS, TREE_LAST, TREE_MID, TREE_PIPE, TREE_SPACE};
use crate::render::style::Style;
use crate::render::width::{str_width, truncate_line, wrap_line};
use crate::transcript::chat::Detail;
use crate::{Line, Span};

#[derive(Debug, Clone, PartialEq)]
pub enum SwarmRow {
  Sent { to: String, text: String },
  Reply { from: String, text: String },
  Roster(Vec<RosterLine>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RosterLine {
  pub tree: String,
  pub name: String,
  pub status: String,
  pub admission: Option<ModelAdmission>,
  pub depth: usize,
  pub model: String,
  pub note: Option<String>,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct FamilyMember<'a> {
  pub(crate) entry: &'a Value,
  pub(crate) depth: usize,
  pub(crate) parent: Option<usize>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum AgentLookup<'a> {
  Found(&'a Value),
  Ambiguous(Vec<String>),
  Unknown,
}

fn field<'a>(value: &'a Value, name: &str) -> Option<&'a str> {
  value
    .get(name)
    .and_then(Value::as_str)
    .filter(|text| !text.is_empty())
}

fn session_name(entry: &Value) -> Option<&str> {
  field(&entry["summary"], "sessionName")
}

#[must_use]
pub(crate) fn agent_name(entry: &Value) -> String {
  session_name(entry)
    .or_else(|| field(&entry["summary"], "activeSessionId"))
    .or_else(|| field(entry, "agentId"))
    .unwrap_or("agent")
    .to_string()
}

#[must_use]
pub(crate) fn family_members<'a>(
  roster: &'a [Value],
  root: &SessionIdentity,
) -> Vec<FamilyMember<'a>> {
  let found = descendant_entries_with_depth(roster, root);
  let identities: Vec<Vec<String>> = found
    .iter()
    .map(|(entry, _)| summary_identity_keys(&entry["summary"]))
    .collect();
  let mut by_identity = std::collections::HashMap::<&str, Vec<usize>>::new();
  for (index, keys) in identities.iter().enumerate() {
    for key in keys {
      by_identity.entry(key.as_str()).or_default().push(index);
    }
  }
  let mut parents: Vec<Option<usize>> = found
    .iter()
    .enumerate()
    .map(|(index, (entry, depth))| {
      if *depth <= 1 {
        return None;
      }
      summary_parent_keys(&entry["summary"])
        .iter()
        .filter_map(|key| {
          by_identity
            .get(key.as_str())?
            .iter()
            .copied()
            .find(|other| *other != index)
        })
        .min()
    })
    .collect();
  let mut by_place: Vec<usize> = (0..found.len()).collect();
  by_place.sort_by_key(|index| sibling_rank(found[*index].0));
  let mut children = vec![Vec::new(); found.len()];
  for &child in &by_place {
    if let Some(parent) = parents[child] {
      children[parent].push(child);
    }
  }
  let mut ordered = Vec::with_capacity(found.len());
  let mut visited = vec![false; found.len()];
  let rooted = rooted_members(&parents);
  for start in by_place.iter().copied() {
    if visited[start] || parents[start].is_some() && rooted[start] {
      continue;
    }
    parents[start] = None;
    let mut stack = vec![start];
    while let Some(index) = stack.pop() {
      if std::mem::replace(&mut visited[index], true) {
        continue;
      }
      ordered.push(index);
      stack.extend(
        children[index]
          .iter()
          .rev()
          .copied()
          .filter(|child| !visited[*child]),
      );
    }
  }
  let mut position = vec![0; found.len()];
  for (at, index) in ordered.iter().enumerate() {
    position[*index] = at;
  }
  ordered
    .iter()
    .map(|index| FamilyMember {
      entry: found[*index].0,
      depth: found[*index].1,
      parent: parents[*index].map(|parent| position[parent]),
    })
    .collect()
}

fn sibling_rank(entry: &Value) -> (u8, &str) {
  let summary = &entry["summary"];
  let role = summary
    .get("treeRole")
    .and_then(|role| TreeRole::deserialize(role).ok());
  match role {
    Some(TreeRole::Root | TreeRole::Left | TreeRole::Right | TreeRole::Integrator) => {
      (0, field(summary, "treePath").unwrap_or_default())
    }
    Some(TreeRole::Help) => (1, ""),
    None => (2, ""),
  }
}

fn rooted_members(parents: &[Option<usize>]) -> Vec<bool> {
  let mut rooted = vec![None; parents.len()];
  let mut visiting = vec![false; parents.len()];
  let mut path = Vec::new();
  for start in 0..parents.len() {
    if rooted[start].is_some() {
      continue;
    }
    let mut current = Some(start);
    let reaches_root = loop {
      let Some(index) = current else {
        break true;
      };
      if let Some(rooted) = rooted[index] {
        break rooted;
      }
      if std::mem::replace(&mut visiting[index], true) {
        break false;
      }
      path.push(index);
      current = parents[index];
    };
    for index in path.drain(..) {
      rooted[index] = Some(reaches_root);
    }
  }
  rooted
    .into_iter()
    .map(|rooted| rooted.unwrap_or(false))
    .collect()
}

pub(crate) fn live_trees<'a>(
  members: &[FamilyMember<'a>],
  live: impl Fn(&FamilyMember<'a>) -> bool,
) -> Vec<FamilyMember<'a>> {
  let mut top = Vec::with_capacity(members.len());
  let mut kept_top = vec![false; members.len()];
  for (index, member) in members.iter().enumerate() {
    let own = member.parent.map_or(index, |parent| top[parent]);
    top.push(own);
    if live(member) {
      kept_top[own] = true;
    }
  }
  let mut moved_to: Vec<usize> = vec![0; members.len()];
  let mut out = Vec::new();
  for (index, member) in members.iter().enumerate() {
    if !kept_top[top[index]] {
      continue;
    }
    moved_to[index] = out.len();
    out.push(FamilyMember {
      entry: member.entry,
      depth: member.depth,
      parent: member.parent.map(|parent| moved_to[parent]),
    });
  }
  out
}

fn member_path(members: &[FamilyMember<'_>], member: &FamilyMember<'_>, root_name: &str) -> String {
  let parent = member.parent.map_or_else(
    || root_name.to_string(),
    |parent| agent_name(members[parent].entry),
  );
  format!("{parent}/{}", agent_name(member.entry))
}

#[must_use]
pub(crate) fn resolve_agent<'a>(
  members: &[FamilyMember<'a>],
  root_name: &str,
  token: &str,
) -> AgentLookup<'a> {
  let named: Vec<&FamilyMember<'a>> = members
    .iter()
    .filter(|member| session_name(member.entry) == Some(token))
    .collect();
  if let [only] = named.as_slice() {
    return AgentLookup::Found(only.entry);
  }
  let by_id = members.iter().find(|member| {
    let summary = &member.entry["summary"];
    ["activeSessionId", "sessionId", "rlmChildId"]
      .iter()
      .any(|name| field(summary, name) == Some(token))
      || field(member.entry, "agentId") == Some(token)
  });
  if let Some(member) = by_id {
    return AgentLookup::Found(member.entry);
  }
  let by_path: Vec<&FamilyMember<'a>> = members
    .iter()
    .filter(|member| member_path(members, member, root_name) == token)
    .collect();
  if let [only] = by_path.as_slice() {
    return AgentLookup::Found(only.entry);
  }
  if named.is_empty() {
    AgentLookup::Unknown
  } else {
    AgentLookup::Ambiguous(
      named
        .iter()
        .map(|member| member_path(members, member, root_name))
        .collect(),
    )
  }
}

#[must_use]
pub(crate) fn status_label(entry: &Value) -> String {
  if let Some(label) = field(entry, "statusLabel") {
    return label.to_string();
  }
  if entry.get("queuedChild").and_then(Value::as_bool) == Some(true) {
    return "queued".to_string();
  }
  match (entry_status(entry), field(&entry["summary"], "taskState")) {
    (AgentRosterStatus::Running, _) => "running",
    (AgentRosterStatus::Idle | AgentRosterStatus::Inactive, Some("error")) => "failed",
    (AgentRosterStatus::Idle | AgentRosterStatus::Inactive, Some("completed")) => "done",
    (AgentRosterStatus::Idle, _) => "idle",
    (AgentRosterStatus::Inactive, _) => "inactive",
  }
  .to_string()
}

fn admission_word(admission: ModelAdmission) -> &'static str {
  match admission {
    ModelAdmission::Queued => "queued",
    ModelAdmission::Generating => "generating",
  }
}

fn note(entry: &Value) -> Option<String> {
  let text = field(&entry["summary"], "note")?;
  let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
  (!line.is_empty()).then_some(line)
}

#[must_use]
pub(crate) fn roster_lines(members: &[FamilyMember<'_>]) -> Vec<RosterLine> {
  let mut last = vec![false; members.len()];
  let mut seen_parent = vec![false; members.len() + 1];
  for (index, member) in members.iter().enumerate().rev() {
    let parent = member.parent.unwrap_or(members.len());
    last[index] = !std::mem::replace(&mut seen_parent[parent], true);
  }
  members
    .iter()
    .enumerate()
    .map(|(index, member)| {
      let mut cells = vec![if last[index] { TREE_LAST } else { TREE_MID }];
      let mut ancestor = member.parent;
      while let Some(at) = ancestor {
        cells.push(if last[at] { TREE_SPACE } else { TREE_PIPE });
        ancestor = members[at].parent;
      }
      cells.reverse();
      RosterLine {
        tree: cells.concat(),
        name: agent_name(member.entry),
        status: status_label(member.entry),
        admission: summary_admission(&member.entry["summary"]),
        depth: member.depth,
        model: crate::agents::agents_view_forest::session_model(&member.entry["summary"]),
        note: note(member.entry),
      }
    })
    .collect()
}

#[must_use]
pub(crate) fn mention_items(members: &[FamilyMember<'_>], root_name: &str) -> Vec<CompletionItem> {
  let names: Vec<_> = members
    .iter()
    .map(|member| agent_name(member.entry))
    .collect();
  let mut counts = std::collections::HashMap::<&str, usize>::new();
  for name in &names {
    *counts.entry(name.as_str()).or_default() += 1;
  }
  members
    .iter()
    .zip(&names)
    .map(|(member, name)| {
      let handle = if counts[name.as_str()] > 1 {
        member_path(members, member, root_name)
      } else {
        name.clone()
      };
      let status = status_label(member.entry);
      let description = if let Some(admission) = summary_admission(&member.entry["summary"]) {
        format!("agent, {status}, {}", admission_word(admission))
      } else {
        format!("agent, {status}")
      };
      CompletionItem {
        value: format!("@{handle}"),
        label: handle,
        description: Some(description),
        argument_hint: None,
        source_tag: None,
        path_row: None,
      }
    })
    .collect()
}

fn wrapped(spans: &Line, width: usize) -> Vec<Line> {
  let content = width.saturating_sub(1).max(1);
  wrap_line(spans, content)
    .into_iter()
    .enumerate()
    .map(|(index, row)| {
      let mut out: Line = vec![Span::raw(if index == 0 { " " } else { "   " })];
      out.extend(row);
      out
    })
    .collect()
}

fn sent_rows(to: &str, text: &str, theme: &Theme, width: usize) -> Vec<Line> {
  let label = theme.fg_style(ThemeColor::Accent);
  let body = theme.fg_style(ThemeColor::UserMessageText);
  let mut out = Vec::new();
  for (index, paragraph) in text.split('\n').enumerate() {
    let mut line: Line = Vec::new();
    if index == 0 {
      line.push(Span::styled(format!("you {ARROW} {to}:"), label));
      line.push(Span::raw(" "));
    } else {
      line.push(Span::raw("  "));
    }
    line.push(Span::styled(paragraph.to_string(), body));
    out.extend(wrapped(&line, width));
  }
  out
}

fn reply_rows(from: &str, text: &str, detail: Detail, theme: &Theme, width: usize) -> Vec<Line> {
  let dim = theme.fg_style(ThemeColor::Dim);
  let head = format!("{from} {ARROW} you:");
  match detail {
    Detail::All => text
      .split('\n')
      .enumerate()
      .flat_map(|(index, paragraph)| {
        let text = if index == 0 {
          format!("{head} {paragraph}")
        } else {
          format!("  {paragraph}")
        };
        wrapped(&vec![Span::styled(text, dim)], width)
      })
      .collect(),
    Detail::Overview | Detail::Details => {
      let mut lines = text.lines().filter(|line| !line.trim().is_empty());
      let first = lines.next().unwrap_or_default().trim();
      let more = if lines.next().is_some() { ELLIPSIS } else { "" };
      let row: Line = vec![
        Span::raw(" "),
        Span::styled(format!("{head} {first}{more}"), dim),
      ];
      vec![truncate_line(&row, width, ELLIPSIS)]
    }
  }
}

fn status_style(theme: &Theme, status: &str) -> Style {
  theme.fg_style(match status {
    "running" => ThemeColor::Success,
    "failed" => ThemeColor::Error,
    "queued" | "recovering" => ThemeColor::Warning,
    _ => ThemeColor::Muted,
  })
}

fn roster_rows(lines: &[RosterLine], theme: &Theme, width: usize) -> Vec<Line> {
  let muted = theme.fg_style(ThemeColor::Muted);
  let dim = theme.fg_style(ThemeColor::Dim);
  let running = lines.iter().filter(|line| line.status == "running").count();
  let mut out = vec![vec![
    Span::raw(" "),
    Span::styled(
      format!("agents: {} ({running} running)", lines.len()),
      muted,
    ),
  ]];
  let status_text = |line: &RosterLine| {
    if let Some(admission) = line.admission {
      format!("{} ({})", line.status, admission_word(admission))
    } else {
      line.status.clone()
    }
  };
  let name_width = lines
    .iter()
    .map(|line| str_width(&line.tree) + str_width(&line.name))
    .max()
    .unwrap_or(0);
  let status_width = lines
    .iter()
    .map(|line| str_width(&status_text(line)))
    .max()
    .unwrap_or(0);
  let model_width = lines
    .iter()
    .map(|line| str_width(&line.model))
    .max()
    .unwrap_or(0);
  for line in lines {
    let status = status_text(line);
    let name_pad = name_width - str_width(&line.tree) - str_width(&line.name);
    let mut row: Line = vec![
      Span::raw(" "),
      Span::styled(line.tree.clone(), dim),
      Span::styled(line.name.clone(), theme.fg_style(ThemeColor::Accent)),
      Span::raw(" ".repeat(name_pad + 2)),
      Span::styled(
        format!("{status:<status_width$}"),
        status_style(theme, &line.status),
      ),
      Span::styled(
        format!("  depth {}  {:<model_width$}", line.depth, line.model),
        muted,
      ),
    ];
    if let Some(note) = &line.note {
      row.push(Span::styled(format!("  {note}"), dim));
    }
    out.push(truncate_line(&row, width, ELLIPSIS));
  }
  out
}

pub(crate) fn render_swarm_row(
  row: &SwarmRow,
  detail: Detail,
  theme: &Theme,
  width: usize,
  leading: bool,
) -> Vec<Line> {
  let mut out = Vec::new();
  if leading {
    out.push(Vec::new());
  }
  out.extend(match row {
    SwarmRow::Sent { to, text } => sent_rows(to, text, theme, width),
    SwarmRow::Reply { from, text } => reply_rows(from, text, detail, theme, width),
    SwarmRow::Roster(lines) => roster_rows(lines, theme, width),
  });
  out
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod navigation_tests;
