use serde_json::Value;

use super::{is_summary_row_identity, AgentsViewRow, RowKind, SelectionKey};

/// Both drill-in walks follow the first row with each identity. Bound
/// the walk even for malformed cyclic links.
pub(crate) fn ancestor_rows<'a>(
    rows: &'a [AgentsViewRow],
    mut parent: Option<&'a str>,
) -> impl Iterator<Item = &'a AgentsViewRow> {
    std::iter::from_fn(move || {
        let identity = parent?;
        let row = rows.iter().find(|row| row.identity == identity)?;
        parent = row.parent_identity.as_deref();
        Some(row)
    })
    .take(rows.len())
}

/// Session ids of every ancestor of a nested row, root-most first (TS
/// `collectSubagentAncestorSessionIds`): the chain the view re-expands
/// when the drilled-in child returns to it.
#[must_use]
pub fn ancestor_session_ids(rows: &[AgentsViewRow], parent_identity: Option<&str>) -> Vec<String> {
    let mut ancestors: Vec<_> = ancestor_rows(rows, parent_identity)
        .take_while(|row| row.kind != RowKind::SubagentSummary)
        .map(|row| {
            row.summary
                .get("sessionId")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string()
        })
        .collect();
    ancestors.reverse();
    ancestors
}

/// Resolve the selection after a rebuild (TS
/// `resolveAgentsViewSelectionState`): an exact nested identity wins,
/// then the active session id, exact agent identity and session id. An unresolvable anchor keeps
/// the bounded current index, else the first selectable row. A summary
/// line identity pins the fallbacks to summary rows, which reuse their
/// parent's session key.
pub fn resolve_selection(
    rows: &[AgentsViewRow],
    current: usize,
    identity: Option<&str>,
    key: Option<&SelectionKey>,
) -> usize {
    if rows.is_empty() {
        return 0;
    }
    // Nested rows can reuse their parent's key. Find the first exact
    // match once, even when the active id takes priority over it.
    let exact = identity.and_then(|id| {
        rows.iter()
            .position(|row| row.selectable() && row.identity == id)
    });
    if let Some(index) = exact.filter(|&index| rows[index].kind != RowKind::Agent) {
        return index;
    }
    let summary_only = identity.is_some_and(is_summary_row_identity);
    let by_key = |id: &str, field: fn(&Value) -> Option<&Value>| {
        rows.iter().position(|row| {
            row.selectable()
                && (!summary_only || row.kind == RowKind::SubagentSummary)
                && field(&row.summary).and_then(Value::as_str) == Some(id)
        })
    };
    let active = key
        .and_then(|key| key.active_session_id.as_deref())
        .and_then(|id| {
            by_key(id, |summary| {
                summary.get("activeSessionId").or_else(|| summary.get("id"))
            })
        });
    let session = key.and_then(|key| key.session_id.as_deref());
    if let Some(index) = active
        .or(exact)
        .or_else(|| session.and_then(|id| by_key(id, |summary| summary.get("sessionId"))))
    {
        return index;
    }
    let bounded = current.min(rows.len() - 1);
    if rows[bounded].selectable() {
        return bounded;
    }
    rows.iter()
        .position(AgentsViewRow::selectable)
        .unwrap_or(bounded)
}
