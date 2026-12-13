use std::collections::{HashMap, HashSet};

use serde_json::Value;

use super::lineage::{is_subagent_descendant, Hierarchy};
use super::summary::get_str;
use super::{
    session_model, session_title, AgentsViewRow, AgentsViewScope, Rollup, RowKind,
    SUMMARY_ROW_PREFIX,
};
use crate::agents_view_state::{
    now_ms, relative_age, section_rank, summary_for_record, Section, UnifiedRecord,
};
use crate::glyphs::{TREE_LAST, TREE_MID, TREE_PIPE, TREE_SPACE};
use crate::subagents::{summary_identity_keys, summary_parent_keys};

struct BaseRow {
    section: Section,
    identity: String,
    summary: Value,
    title: String,
    model: String,
    age: String,
    recursive_cost: f64,
    /// Every descendant's spend (the running line's cost cell): the
    /// rollup's descendant total, status-independent.
    descendant_cost: f64,
    descendant_count: usize,
    running_subagent_count: usize,
    search_score: Option<f64>,
}

/// Build the session-list rows (TS `buildAgentsViewRows`, plus the
/// operator's one-line subagent summary): top-level agents, each with
/// its ONE subagents line (`N subagents (M running)` -- N = the full
/// roster, M = the running subset -- expanding to the whole roster in
/// one group, running rows first). A live tree (its top-level agent or
/// any descendant runs) renders whole instead: every descendant under
/// its parent with tree guides, siblings in spawn order. `expanded`
/// holds the parent row identities whose lines are open; `program_shown`
/// holds the parent identities whose spawn programs render inside the
/// open list (TS `programShownParents`); `rollups` carries the unfiltered
/// hierarchy totals; a scope excludes its root and lifts its direct
/// children to top-level rows.
pub(crate) fn build_rows<S: std::hash::BuildHasher + Default>(
    records: &[UnifiedRecord],
    scope: Option<&AgentsViewScope>,
    expanded: &HashSet<String, S>,
    program_shown: &HashSet<String, S>,
    rollups: &HashMap<String, Rollup, S>,
    anchor: Option<&str>,
) -> Vec<AgentsViewRow> {
    let now = now_ms();
    let mut base: Vec<BaseRow> = Vec::with_capacity(records.len());
    for record in records {
        let summary = summary_for_record(record);
        let created = summary.get("created").and_then(Value::as_str);
        let modified = summary.get("modified").and_then(Value::as_str);
        let age = if summary.get("activeSessionId").is_some_and(Value::is_string) {
            created.or(modified)
        } else {
            modified.or(created)
        };
        let rollup = rollups.get(&record.identity).copied().unwrap_or_default();
        let model = session_model(&summary);
        base.push(BaseRow {
            section: record.section,
            search_score: record.search_score,
            identity: record.identity.clone(),
            title: session_title(&summary),
            model,
            age: relative_age(age, now),
            recursive_cost: rollup.cost,
            descendant_cost: rollup.descendants,
            descendant_count: rollup.descendant_count,
            running_subagent_count: 0,
            summary,
        });
    }
    // The scope root's aliases lift its direct children to top-level
    // rows. This lookup, unlike the record scope, uses the first match
    // of either key in display order.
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
                let parent = hierarchy.parents[index].map(|parent| base[parent].identity.as_str());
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
        if is_live(&base[root]) {
            forest.emit_tree(root, 0, None, None, "", &mut rows);
        } else {
            forest.emit(root, 0, None, &mut rows);
        }
    }
    rows
}

/// The first resolved parent decides nesting (TS `findParentRow`).
/// Check lineage only against that parent: a live child must be a
/// subagent or depth-consistently bound to it; a deeper saved child
/// already has subagent runtime kind. Forks and children whose parent
/// hasn't streamed in yet stay reachable as roots.
fn row_hierarchy(
    records: &[UnifiedRecord],
    base: &[BaseRow],
    scope_root: Option<usize>,
) -> Hierarchy {
    let by_summary_key: HashMap<String, usize> = base
        .iter()
        .enumerate()
        .flat_map(|(index, row)| {
            summary_identity_keys(&row.summary)
                .into_iter()
                .map(move |key| (key, index))
        })
        .collect();
    let parents = base
        .iter()
        .enumerate()
        .map(|(index, row)| {
            let keys = summary_parent_keys(&row.summary);
            if scope_root
                .is_some_and(|root| keys.iter().any(|key| records[root].aliases.contains(key)))
            {
                return None;
            }
            keys.iter()
                .find_map(|key| by_summary_key.get(key).copied())
                .filter(|&parent| {
                    parent != index && is_subagent_descendant(&records[index], &records[parent])
                })
        })
        .collect();
    Hierarchy::new(parents)
}

/// Busy-descendant tally over the visible forest. Filtered children
/// still bill through the unfiltered rollups when available.
fn tally<S: std::hash::BuildHasher>(
    base: &mut [BaseRow],
    hierarchy: &Hierarchy,
    rollups: &HashMap<String, Rollup, S>,
) {
    for &index in hierarchy.breadth_first().iter().rev() {
        let mut running = 0;
        let mut descendants = 0;
        let mut descendants_cost = 0.0;
        for &child in &hierarchy.children[index] {
            running += usize::from(base[child].section == Section::Running)
                + base[child].running_subagent_count;
            descendants += 1 + base[child].descendant_count;
            descendants_cost += base[child].recursive_cost;
        }
        let row = &mut base[index];
        row.running_subagent_count = running;
        if !rollups.contains_key(&row.identity) {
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

/// Whether a top-level row heads a live tree: it runs, or a descendant
/// does (`running_subagent_count` folds the whole subtree).
fn is_live(row: &BaseRow) -> bool {
    row.section == Section::Running || row.running_subagent_count > 0
}

/// The assembled forest one emit pass walks.
struct RowForest<'a, S: std::hash::BuildHasher + Default> {
    base: &'a [BaseRow],
    children: &'a [Vec<usize>],
    expanded: &'a HashSet<String, S>,
    /// The parents whose spawn programs render inside their open list
    /// (TS `programShownParents`).
    program_shown: &'a HashSet<String, S>,
    anchor: Option<&'a str>,
}

impl<S: std::hash::BuildHasher + Default> RowForest<'_, S> {
    /// Emit one row, then its ONE summary line, then its expanded
    /// children (TS `emit`): depth and parent identity come from the
    /// walk. The line expands to the FULL roster in one group -- the
    /// running children first (each carrying its own running state and
    /// its own nested line), the not-running children after -- so every
    /// descendant is reachable through the nesting alone.
    fn emit(
        &self,
        index: usize,
        depth: usize,
        parent_identity: Option<&str>,
        rows: &mut Vec<AgentsViewRow>,
    ) {
        let row = &self.base[index];
        rows.push(agents_row(row, depth, parent_identity));
        let children = &self.children[index];
        if children.is_empty() {
            return;
        }
        let summary = self.summary_line(row, children, depth + 1, None);
        let expanded = summary.expanded;
        rows.push(summary);
        if !expanded {
            return;
        }
        let mut sorted = children.clone();
        sorted.sort_by(|a, b| compare_base(&self.base[*a], &self.base[*b], self.anchor));
        // No running child can be here: a running descendant makes
        // its whole tree live, which uses `emit_tree` instead.
        for (group_index, (code, kids)) in self
            .spawn_groups(&row.identity, sorted)
            .into_iter()
            .enumerate()
        {
            if let Some(code) = code {
                rows.extend(spawn_code_rows(row, code, depth + 1, group_index, None));
            }
            for child in kids {
                self.emit(child, depth + 1, Some(&row.identity), rows);
            }
        }
    }

    /// Emit one live-tree row, then its branches: the children that run
    /// (or have running descendants) in spawn order, each with its tree
    /// guide, then ONE `N not running` line folding the settled children
    /// (open, it lists them in spawn order). `guide` is the row's own
    /// guide (`None` for the tree's top row); `trunk` holds the cells
    /// every guide below this row starts with.
    fn emit_tree(
        &self,
        index: usize,
        depth: usize,
        parent_identity: Option<&str>,
        guide: Option<String>,
        trunk: &str,
        rows: &mut Vec<AgentsViewRow>,
    ) {
        let row = &self.base[index];
        let mut tree_row = agents_row(row, depth, parent_identity);
        tree_row.guide = guide;
        let children = &self.children[index];
        tree_row.has_spawn_code = self.has_spawn_code(children);
        rows.push(tree_row);
        if children.is_empty() {
            return;
        }
        let (mut live, mut settled): (Vec<usize>, Vec<usize>) = children
            .iter()
            .copied()
            .partition(|child| is_live(&self.base[*child]));
        let spawn_order = |&a: &usize, &b: &usize| compare_spawn(&self.base[a], &self.base[b]);
        live.sort_by(spawn_order);
        let end = if settled.is_empty() {
            BranchEnd::Closes
        } else {
            BranchEnd::FoldFollows
        };
        let groups = self.emit_branches(row, live, depth + 1, trunk, end, 0, rows);
        if matches!(end, BranchEnd::FoldFollows) {
            // Sort before summing: the display order also fixes floating-point addition order.
            settled.sort_by(spawn_order);
            let summary = self.summary_line(
                row,
                &settled,
                depth + 1,
                Some(format!("{trunk}{TREE_LAST}")),
            );
            let expanded = summary.expanded;
            rows.push(summary);
            if !expanded {
                return;
            }
            self.emit_branches(
                row,
                settled,
                depth + 2,
                &format!("{trunk}{TREE_SPACE}"),
                BranchEnd::Closes,
                groups,
                rows,
            );
        }
    }

    fn has_spawn_code(&self, children: &[usize]) -> bool {
        children
            .iter()
            .any(|&child| spawn_code(&self.base[child].summary).is_some())
    }

    /// Both folds belong to the same parent and expansion set. A live
    /// tree's closing line bills just its settled branches; an ordinary
    /// summary bills the full rollup, including deleted descendants.
    fn summary_line(
        &self,
        parent: &BaseRow,
        children: &[usize],
        depth: usize,
        guide: Option<String>,
    ) -> AgentsViewRow {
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
        AgentsViewRow {
            kind: RowKind::SubagentSummary,
            section: parent.section,
            identity: format!("{SUMMARY_ROW_PREFIX}{}", parent.identity),
            parent_identity: Some(parent.identity.clone()),
            summary: parent.summary.clone(),
            title,
            model: String::new(),
            cost,
            age: String::new(),
            depth,
            guide,
            descendant_count: 0,
            running_subagent_count: running,
            expanded: self.expanded.contains(&parent.identity),
            has_spawn_code: self.has_spawn_code(children),
        }
    }

    /// Emit `kids` of `parent` as live-tree branches under `trunk`, each
    /// program group's code above its children; `end` says whether the
    /// last kid closes the parent's branches. Code groups number from
    /// `first_group` (unique code-row identities across one parent's
    /// branch lists); returns the next free group number.
    #[allow(clippy::too_many_arguments)] // one recursive pass's whole state
    fn emit_branches(
        &self,
        parent: &BaseRow,
        kids: Vec<usize>,
        depth: usize,
        trunk: &str,
        end: BranchEnd,
        first_group: usize,
        rows: &mut Vec<AgentsViewRow>,
    ) -> usize {
        let total = kids.len();
        let program_guide = format!("{trunk}{TREE_PIPE}");
        let mut emitted = 0;
        let mut next_group = first_group;
        for (code, group) in self.spawn_groups(&parent.identity, kids) {
            if let Some(code) = code {
                rows.extend(spawn_code_rows(
                    parent,
                    code,
                    depth,
                    next_group,
                    Some(&program_guide),
                ));
            }
            next_group += 1;
            for child in group {
                emitted += 1;
                let (own, below) = match (emitted == total, end) {
                    (true, BranchEnd::Closes) => (TREE_LAST, TREE_SPACE),
                    (true, BranchEnd::FoldFollows)
                    | (false, BranchEnd::Closes | BranchEnd::FoldFollows) => (TREE_MID, TREE_PIPE),
                };
                self.emit_tree(
                    child,
                    depth,
                    Some(&parent.identity),
                    Some(format!("{trunk}{own}")),
                    &format!("{trunk}{below}"),
                    rows,
                );
            }
        }
        next_group
    }

    /// TS `groupChildrenBySpawnCode`: while the parent's program shows,
    /// each spawn cell's code renders once above the children it launched
    /// (groups in first-child order). Hidden keeps `ordered` as one group.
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
            let code = spawn_code(&self.base[child].summary);
            match groups.iter_mut().find(|(group, _)| *group == code) {
                Some((_, kids)) => kids.push(child),
                None => groups.push((code, vec![child])),
            }
        }
        groups
    }
}

/// How a live-tree branch list ends: its last branch closes the parent's
/// branches, or the parent's `N not running` line follows it.
#[derive(Debug, Clone, Copy)]
enum BranchEnd {
    Closes,
    FoldFollows,
}

/// One session row's rendered fields (the display-side slice the layout
/// and the open action read).
fn agents_row(row: &BaseRow, depth: usize, parent_identity: Option<&str>) -> AgentsViewRow {
    AgentsViewRow {
        kind: if parent_identity.is_some() {
            RowKind::Subagent
        } else {
            RowKind::Agent
        },
        section: row.section,
        identity: row.identity.clone(),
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

/// TS `hasSpawnCode` (agents-view-state.ts:1021-1023): the summary's
/// `spawnCode` is a string with a non-blank trim. The ONE predicate --
/// and the value the program rows render, never a second read.
fn spawn_code(summary: &Value) -> Option<&str> {
    let code = summary.get("spawnCode").and_then(Value::as_str)?;
    (!code.trim().is_empty()).then_some(code)
}

/// TS `MAX_SPAWN_CODE_LINES` (agents-view-state.ts:67): the program
/// body's row cap, so a long spawn cell cannot flood the view.
const MAX_SPAWN_CODE_LINES: usize = 10;

/// TS `buildSpawnCodeRows` (agents-view-state.ts:1051-1083): one spawn
/// cell's program as read-only rows -- the code's lines (trailing
/// whitespace stripped, capped, the remainder counted), wrapped in
/// blank pad rows. Each row reuses the parent's section and summary and
/// carries the code line in `title` (code rows are never selected,
/// searched, or deleted, so no separate code field exists). `guide` is
/// the tree guide inside a live tree.
fn spawn_code_rows(
    parent: &BaseRow,
    code: &str,
    depth: usize,
    group_index: usize,
    guide: Option<&str>,
) -> Vec<AgentsViewRow> {
    let make_row = |title: &str, line_index: &str| AgentsViewRow {
        kind: RowKind::Code,
        section: parent.section,
        identity: format!("code:{}:{group_index}:{line_index}", parent.identity),
        parent_identity: Some(parent.identity.clone()),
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
    // TS `spawnCode.replace(/\s+$/, "")`: strip the trailing whitespace
    // editors leave, then split the program into its lines -- the cap
    // reads the first lines and counts the rest from the one iterator,
    // with no intermediate collection.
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
                if hidden == 1 { "line" } else { "lines" }
            ),
            "more",
        ));
    }
    rows.push(make_row("", "pad-bottom"));
    rows
}

/// Siblings in spawn order: the earliest-created first (a row without a
/// creation time after every dated one), then title, then session id.
fn compare_spawn(a: &BaseRow, b: &BaseRow) -> std::cmp::Ordering {
    let created = |row: &BaseRow| {
        let time =
            get_str(&row.summary, "created").and_then(crate::agents_view_state::iso_to_unix_ms);
        (time.is_none(), time)
    };
    created(a)
        .cmp(&created(b))
        .then_with(|| finalize_base(a, b))
}

/// TS `compareAgentsViewRows`: section rank, then empty sessions sink,
/// then recency, then title, then session id.
fn compare_base(a: &BaseRow, b: &BaseRow, anchor: Option<&str>) -> std::cmp::Ordering {
    let newest_first = |field| {
        let time =
            |row: &BaseRow| crate::agents_view_state::timestamp_ms(get_str(&row.summary, field));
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
            let empty = |row: &BaseRow| {
                row.summary
                    .get("messageCount")
                    .and_then(Value::as_u64)
                    .unwrap_or(0)
                    == 0
                    && get_str(&row.summary, "sessionId") != anchor
            };
            section_rank(a.section)
                .cmp(&section_rank(b.section))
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

/// The shared final tiebreaks: title, then session id.
fn finalize_base(a: &BaseRow, b: &BaseRow) -> std::cmp::Ordering {
    a.title
        .cmp(&b.title)
        .then_with(|| get_str(&a.summary, "sessionId").cmp(&get_str(&b.summary, "sessionId")))
}
