use std::collections::{HashMap, HashSet};

use serde_json::{json, Value};

use crate::state_getters::empty_usage;

use super::CachedWalk;

#[cfg(test)]
mod tests;

pub(super) fn id(row: &Value) -> Option<&str> {
    row.get("id").and_then(Value::as_str)
}

pub(super) fn children(
    cached: Option<&CachedWalk>,
    invalidated: &HashSet<String>,
    snapshots: &[Value],
) -> Vec<Value> {
    // Index only the live roster. A newly live child's last persisted row
    // fills a missing body; a live body always takes precedence.
    let mut live: HashMap<&str, Option<&Value>> = snapshots
        .iter()
        .map(|snapshot| (id(snapshot).unwrap_or_default(), None))
        .collect();
    if let Some(walk) = cached.filter(|_| !live.is_empty()) {
        for node in &walk.persisted {
            if let Some(body) = id(node).and_then(|id| live.get_mut(id)) {
                *body = Some(node);
            }
        }
    }

    let mut children =
        Vec::with_capacity(snapshots.len() + cached.map_or(0, |walk| walk.persisted.len()));
    for snapshot in snapshots {
        let id = id(snapshot).unwrap_or_default();
        if invalidated.contains(id) {
            // A deletion that outran roster removal must not bring the row back.
            continue;
        }
        let body = cached
            .and_then(|walk| walk.live_nodes.get(id))
            .or_else(|| live.get(id).copied().flatten())
            .cloned();
        children.push(live_node(snapshot, body));
    }

    if let Some(walk) = cached {
        let visible = |id: &str| !live.contains_key(id) && !invalidated.contains(id);
        // A settled child keeps its last body until the walk files it on disk.
        children.extend(
            walk.live_nodes
                .values()
                .filter(|node| id(node).is_some_and(visible))
                .cloned(),
        );
        children.extend(
            walk.persisted
                .iter()
                .filter(|node| id(node).is_none_or(visible))
                .cloned(),
        );
    }
    children
}

pub(super) fn live_node(snapshot: &Value, body: Option<Value>) -> Value {
    let mut node = body.unwrap_or_else(|| {
        json!({
            "ownUsage": empty_usage(),
            "totalUsage": empty_usage(),
            "children": [],
        })
    });
    node["id"] = snapshot.get("id").cloned().unwrap_or(Value::Null);
    node["label"] = snapshot.get("label").cloned().unwrap_or(Value::Null);
    node["status"] = snapshot.get("status").cloned().unwrap_or(Value::Null);
    node
}
