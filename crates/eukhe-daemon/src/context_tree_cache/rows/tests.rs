use std::collections::{HashMap, HashSet};
use std::time::Instant;

use serde_json::{json, Value};

use super::super::CachedWalk;
use super::children;

fn row(id: &str, label: &str, status: &str, input: u64) -> Value {
    json!({"id": id, "label": label, "status": status, "totalUsage": {"input": input}})
}

#[test]
fn children_preserves_overlay_and_persisted_ordering_rules() {
    let cached = CachedWalk {
        session_id: "session-a".to_string(),
        computed_at: Instant::now(),
        live_nodes: HashMap::from([(
            "shared".to_string(),
            row("shared", "cached live", "idle", 11),
        )]),
        persisted: vec![
            row("duplicate", "first duplicate", "idle", 21),
            json!({"label": "missing id"}),
            row("settled", "on disk", "completed", 31),
            row("duplicate", "last duplicate", "completed", 22),
            row("shared", "persisted shared", "idle", 99),
        ],
    };
    let snapshots = [
        json!({"id": "duplicate", "label": "fresh duplicate", "status": "working"}),
        json!({"id": "duplicate", "label": "second snapshot", "status": "running"}),
        json!({"id": "shared", "label": "fresh shared", "status": "working"}),
    ];

    let actual = children(Some(&cached), &HashSet::new(), &snapshots);

    assert_eq!(
        actual,
        vec![
            row("duplicate", "fresh duplicate", "working", 22),
            row("duplicate", "second snapshot", "running", 22),
            row("shared", "fresh shared", "working", 11),
            json!({"label": "missing id"}),
            row("settled", "on disk", "completed", 31),
        ]
    );
}
