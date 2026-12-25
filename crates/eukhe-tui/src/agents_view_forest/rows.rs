use std::collections::{HashMap, HashSet};

use serde_json::Value;

use super::lineage::{is_subagent_descendant, Hierarchy};
use super::summary::get_str;
use super::{
  session_model, session_title, AgentsViewRow, AgentsViewScope, Rollup, RowKind, SUMMARY_ROW_PREFIX,
};
use crate::agents_view_state::{now_ms, relative_age, Section, UnifiedRecord};
use crate::glyphs::{TREE_LAST, TREE_MID, TREE_PIPE, TREE_SPACE};
use crate::subagents::{summary_identity_keys, summary_parent_keys};

struct BaseRow<'a> {
  section: Section,
  identity: &'a str,
  summary: &'a Value,
  title: String,
  model: String,
  age: String,
  recursive_cost: f64,
  descendant_cost: f64,
  descendant_count: usize,
  running_subagent_count: usize,
  search_score: Option<f64>,
}

pub(crate) fn build_rows<S: std::hash::BuildHasher + Default>(
  records: &[UnifiedRecord],
  scope: Option<&AgentsViewScope>,
  expanded: &HashSet<String, S>,
  program_shown: &HashSet<String, S>,
  rollups: &HashMap<String, Rollup, S>,
  anchor: Option<&str>,
) -> Vec<AgentsViewRow> {
  let now = now_ms();
  let mut base: Vec<BaseRow<'_>> = Vec::with_capacity(records.len());
  for record in records {
    let summary = &record.summary;
    let created = summary.get("created").and_then(Value::as_str);
    let modified = summary.get("modified").and_then(Value::as_str);
    let age = if summary.get("activeSessionId").is_some_and(Value::is_string) {
      created.or(modified)
    } else {
      modified.or(created)
    };
    let rollup = rollups.get(&record.identity).copied().unwrap_or_default();
    let model = session_model(summary);
    base.push(BaseRow {
      section: record.section,
      search_score: record.search_score,
      identity: record.identity.as_str(),
      title: session_title(summary),
      model,
      age: relative_age(age, now),
      recursive_cost: rollup.cost,
      descendant_cost: rollup.descendants,
      descendant_count: rollup.descendant_count,
      running_subagent_count: 0,
      summary,
    });
  }
  let scope_root = scope.and_then(|scope| {
    base.iter().position(|row| {
      scope.session_id.as_deref() == row.summary.get("sessionId").and_then(Value::as_str)
        || scope.active_session_id.as_deref()
          == row.summary.get("activeSessionId").and_then(Value::as_str)
    })
  });
  let hierarchy = row_hierarchy(records, &base, scope_root);
  tally(&mut base, &hierarchy, rollups);

  // A query shows all hits and retained ancestors flat, still carrying
  // parent identities for drill-in. Otherwise only roots start a tree.
  let flat = records.iter().any(|record| record.search_score.is_some());
  let mut visible: Vec<_> = (0..base.len())
    .filter(|&index| Some(index) != scope_root && (flat || hierarchy.parents[index].is_none()))
    .collect();
  visible.sort_by(|&a, &b| compare_base(&base[a], &base[b], anchor));
  if flat {
    return visible
      .into_iter()
      .map(|index| {
        let parent = hierarchy.parents[index].map(|parent| base[parent].identity);
        agents_row(&base[index], 0, parent)
      })
      .collect();
  }
  let forest = RowForest {
    base: &base,
    children: &hierarchy.children,
    expanded,
    program_shown,
    anchor,
  };
  let mut rows = Vec::with_capacity(visible.len());
  for root in visible {
    let tree = is_live(&base[root]).then(TreeGuide::default);
    forest.emit(root, 0, None, tree, &mut rows);
  }
  rows
}

fn row_hierarchy(
  records: &[UnifiedRecord],
  base: &[BaseRow<'_>],
  scope_root: Option<usize>,
) -> Hierarchy {
  let by_summary_key: HashMap<String, usize> = base
    .iter()
    .enumerate()
    .flat_map(|(index, row)| {
      summary_identity_keys(row.summary)
        .into_iter()
        .map(move |key| (key, index))
    })
    .collect();
  let parents = base
    .iter()
    .enumerate()
    .map(|(index, row)| {
      let keys = summary_parent_keys(row.summary);
      if scope_root.is_some_and(|root| keys.iter().any(|key| records[root].aliases.contains(key))) {
        return None;
      }
      keys
        .iter()
        .find_map(|key| by_summary_key.get(key).copied())
        .filter(|&parent| {
          parent != index && is_subagent_descendant(&records[index], &records[parent])
        })
    })
    .collect();
  Hierarchy::new(parents)
}

fn tally<S: std::hash::BuildHasher>(
  base: &mut [BaseRow<'_>],
  hierarchy: &Hierarchy,
  rollups: &HashMap<String, Rollup, S>,
) {
  for &index in hierarchy.breadth_first().iter().rev() {
    let mut running = 0;
    let mut descendants = 0;
    let mut descendants_cost = 0.0;
    for &child in &hierarchy.children[index] {
      running +=
        usize::from(base[child].section == Section::Running) + base[child].running_subagent_count;
      descendants += 1 + base[child].descendant_count;
      descendants_cost += base[child].recursive_cost;
    }
    let row = &mut base[index];
    row.running_subagent_count = running;
    if !rollups.contains_key(row.identity) {
      let own = row
        .summary
        .get("usage")
        .and_then(|usage| usage.get("cost"))
        .and_then(Value::as_f64)
        .unwrap_or(0.0);
      row.descendant_count = descendants;
      row.descendant_cost = descendants_cost;
      row.recursive_cost = own + descendants_cost;
    }
  }
}

fn is_live(row: &BaseRow<'_>) -> bool {
  row.section == Section::Running || row.running_subagent_count > 0
}

#[derive(Default)]
struct TreeGuide {
  own: Option<String>,
  trunk: String,
}

struct RowForest<'a, S: std::hash::BuildHasher + Default> {
  base: &'a [BaseRow<'a>],
  children: &'a [Vec<usize>],
  expanded: &'a HashSet<String, S>,
  program_shown: &'a HashSet<String, S>,
  anchor: Option<&'a str>,
}

impl<S: std::hash::BuildHasher + Default> RowForest<'_, S> {
  fn emit(
    &self,
    index: usize,
    depth: usize,
    parent_identity: Option<&str>,
    tree: Option<TreeGuide>,
    rows: &mut Vec<AgentsViewRow>,
  ) {
    let row = &self.base[index];
    let mut session = agents_row(row, depth, parent_identity);
    let children = &self.children[index];
    let trunk = tree.map(|tree| {
      session.guide = tree.own;
      session.has_spawn_code = self.has_spawn_code(children);
      tree.trunk
    });
    rows.push(session);
    if children.is_empty() {
      return;
    }
    let depth = depth + 1;
    if let Some(trunk) = trunk {
      // Running children (or those with running descendants) stay
      // visible in spawn order. A fold closes the tree when present.
      let (mut live, mut settled): (Vec<_>, Vec<_>) = children
        .iter()
        .copied()
        .partition(|&child| is_live(&self.base[child]));
      let spawn_order = |&a: &usize, &b: &usize| compare_spawn(&self.base[a], &self.base[b]);
      live.sort_by(spawn_order);
      let end = if settled.is_empty() {
        BranchEnd::Closes
      } else {
        BranchEnd::FoldFollows
      };
      let groups = self.emit_branches(row, live, depth, Some(&trunk), end, 0, rows);
      if matches!(end, BranchEnd::Closes) {
        return;
      }
      // Sort before summing: the display order also fixes floating-point addition order.
      settled.sort_by(spawn_order);
      let guide = Some(format!("{trunk}{TREE_LAST}"));
      if self.push_summary(row, &settled, depth, guide, rows) {
        self.emit_branches(
          row,
          settled,
          depth + 1,
          Some(&format!("{trunk}{TREE_SPACE}")),
          BranchEnd::Closes,
          groups,
          rows,
        );
      }
    } else if self.push_summary(row, children, depth, None, rows) {
      // A running descendant makes its whole tree live, so no
      // running child can be here.
      let mut sorted = children.clone();
      sorted.sort_by(|&a, &b| compare_base(&self.base[a], &self.base[b], self.anchor));
      self.emit_branches(row, sorted, depth, None, BranchEnd::Closes, 0, rows);
    }
  }

  fn has_spawn_code(&self, children: &[usize]) -> bool {
    children
      .iter()
      .any(|&child| spawn_code(self.base[child].summary).is_some())
  }

  fn push_summary(
    &self,
    parent: &BaseRow<'_>,
    children: &[usize],
    depth: usize,
    guide: Option<String>,
    rows: &mut Vec<AgentsViewRow>,
  ) -> bool {
    let (title, cost, running) = if guide.is_some() {
      let cost = children
        .iter()
        .map(|&child| self.base[child].recursive_cost)
        .sum();
      (format!("{} not running", children.len()), cost, 0)
    } else {
      let total = parent.descendant_count;
      let running = parent.running_subagent_count;
      (
        format!("{total} subagents ({running} running)"),
        parent.descendant_cost,
        running,
      )
    };
    let expanded = self.expanded.contains(parent.identity);
    rows.push(AgentsViewRow {
      kind: RowKind::SubagentSummary,
      section: parent.section,
      identity: format!("{SUMMARY_ROW_PREFIX}{}", parent.identity),
      parent_identity: Some(parent.identity.to_owned()),
      summary: parent.summary.clone(),
      title,
      model: String::new(),
      cost,
      age: String::new(),
      depth,
      guide,
      descendant_count: 0,
      running_subagent_count: running,
      expanded,
      has_spawn_code: self.has_spawn_code(children),
    });
    expanded
  }

  #[allow(clippy::too_many_arguments)] // one recursive pass's whole state
  fn emit_branches(
    &self,
    parent: &BaseRow<'_>,
    kids: Vec<usize>,
    depth: usize,
    trunk: Option<&str>,
    end: BranchEnd,
    first_group: usize,
    rows: &mut Vec<AgentsViewRow>,
  ) -> usize {
    let total = kids.len();
    let mut emitted = 0;
    let mut next_group = first_group;
    for (code, group) in self.spawn_groups(parent.identity, kids) {
      if let Some(code) = code {
        let program_guide = trunk.map(|trunk| format!("{trunk}{TREE_PIPE}"));
        rows.extend(spawn_code_rows(
          parent,
          code,
          depth,
          next_group,
          program_guide.as_deref(),
        ));
      }
      next_group += 1;
      for child in group {
        emitted += 1;
        let tree = trunk.map(|trunk| {
          let (own, below) = match (emitted == total, end) {
            (true, BranchEnd::Closes) => (TREE_LAST, TREE_SPACE),
            (true, BranchEnd::FoldFollows)
            | (false, BranchEnd::Closes | BranchEnd::FoldFollows) => (TREE_MID, TREE_PIPE),
          };
          TreeGuide {
            own: Some(format!("{trunk}{own}")),
            trunk: format!("{trunk}{below}"),
          }
        });
        self.emit(child, depth, Some(parent.identity), tree, rows);
      }
    }
    next_group
  }

  fn spawn_groups<'b>(
    &'b self,
    parent_identity: &str,
    ordered: Vec<usize>,
  ) -> Vec<(Option<&'b str>, Vec<usize>)> {
    if !self.program_shown.contains(parent_identity) {
      return vec![(None, ordered)];
    }
    let mut groups: Vec<(Option<&str>, Vec<usize>)> = Vec::new();
    for child in ordered {
      let code = spawn_code(self.base[child].summary);
      if let Some((_, kids)) = groups.iter_mut().find(|(group, _)| *group == code) {
        kids.push(child);
      } else {
        groups.push((code, vec![child]));
      }
    }
    groups
  }
}

#[derive(Debug, Clone, Copy)]
enum BranchEnd {
  Closes,
  FoldFollows,
}

fn agents_row(row: &BaseRow<'_>, depth: usize, parent_identity: Option<&str>) -> AgentsViewRow {
  AgentsViewRow {
    kind: if parent_identity.is_some() {
      RowKind::Subagent
    } else {
      RowKind::Agent
    },
    section: row.section,
    identity: row.identity.to_owned(),
    parent_identity: parent_identity.map(str::to_string),
    summary: row.summary.clone(),
    title: row.title.clone(),
    model: row.model.clone(),
    cost: row.recursive_cost,
    age: row.age.clone(),
    depth,
    guide: None,
    descendant_count: row.descendant_count,
    running_subagent_count: row.running_subagent_count,
    expanded: false,
    has_spawn_code: false,
  }
}

fn spawn_code(summary: &Value) -> Option<&str> {
  let code = summary.get("spawnCode").and_then(Value::as_str)?;
  (!code.trim().is_empty()).then_some(code)
}

const MAX_SPAWN_CODE_LINES: usize = 10;

fn spawn_code_rows(
  parent: &BaseRow<'_>,
  code: &str,
  depth: usize,
  group_index: usize,
  guide: Option<&str>,
) -> Vec<AgentsViewRow> {
  let make_row = |title: &str, line_index: &str| AgentsViewRow {
    kind: RowKind::Code,
    section: parent.section,
    identity: format!("code:{}:{group_index}:{line_index}", parent.identity),
    parent_identity: Some(parent.identity.to_owned()),
    summary: parent.summary.clone(),
    title: title.to_string(),
    model: String::new(),
    cost: 0.0,
    age: String::new(),
    depth,
    guide: guide.map(str::to_string),
    descendant_count: 0,
    running_subagent_count: 0,
    expanded: false,
    has_spawn_code: false,
  };
  let mut lines = code.trim_end().split('\n');
  let mut rows: Vec<AgentsViewRow> = Vec::new();
  // A blank panel line above and below pads the program into a clean
  // block (TS :1081-1082).
  rows.push(make_row("", "pad-top"));
  for (line_index, line) in lines.by_ref().take(MAX_SPAWN_CODE_LINES).enumerate() {
    rows.push(make_row(line, &line_index.to_string()));
  }
  let hidden = lines.count();
  if hidden > 0 {
    rows.push(make_row(
      &format!(
        "{} +{hidden} more {}",
        crate::glyphs::ELLIPSIS,
        crate::memory_block::plural_word(hidden as u64, "line", "lines")
      ),
      "more",
    ));
  }
  rows.push(make_row("", "pad-bottom"));
  rows
}

fn compare_spawn(a: &BaseRow<'_>, b: &BaseRow<'_>) -> std::cmp::Ordering {
  let created = |row: &BaseRow<'_>| {
    let time = get_str(row.summary, "created").and_then(crate::agents_view_state::iso_to_unix_ms);
    (time.is_none(), time)
  };
  created(a)
    .cmp(&created(b))
    .then_with(|| finalize_base(a, b))
}

fn compare_base(a: &BaseRow<'_>, b: &BaseRow<'_>, anchor: Option<&str>) -> std::cmp::Ordering {
  let newest_first = |field| {
    let time =
      |row: &BaseRow<'_>| crate::agents_view_state::timestamp_ms(get_str(row.summary, field));
    time(b).cmp(&time(a))
  };
  // Scored hits outrank unscored ancestors. Only unscored rows use
  // section order; within Running, creation is the first time key.
  let priority = match (a.search_score, b.search_score) {
    (Some(left), Some(right)) => left
      .total_cmp(&right)
      .then_with(|| newest_first("lastActivityAt")),
    (Some(_), None) => return std::cmp::Ordering::Less,
    (None, Some(_)) => return std::cmp::Ordering::Greater,
    (None, None) => {
      let empty = |row: &BaseRow<'_>| {
        row
          .summary
          .get("messageCount")
          .and_then(Value::as_u64)
          .unwrap_or(0)
          == 0
          && get_str(row.summary, "sessionId") != anchor
      };
      a.section
        .cmp(&b.section)
        .then_with(|| empty(a).cmp(&empty(b)))
        .then_with(|| {
          if a.section == Section::Running {
            return std::cmp::Ordering::Equal;
          }
          is_live(b)
            .cmp(&is_live(a))
            .then_with(|| newest_first("lastActivityAt"))
        })
    }
  };
  priority
    .then_with(|| newest_first("created"))
    .then_with(|| finalize_base(a, b))
}

fn finalize_base(a: &BaseRow<'_>, b: &BaseRow<'_>) -> std::cmp::Ordering {
  a.title
    .cmp(&b.title)
    .then_with(|| get_str(a.summary, "sessionId").cmp(&get_str(b.summary, "sessionId")))
}
