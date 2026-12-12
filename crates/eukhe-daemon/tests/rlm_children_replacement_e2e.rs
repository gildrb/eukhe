//! RLM children lifecycle on parent runtime replacement: the TS ruling
//! e2e (the #237 flagged divergence, left to the rlm-children surface).
//!
//! TS ground truth (`packages/coding-agent/src/core/agent-session-runtime.ts`
//! and `modes/daemon/daemon-mode.ts`): every whole-runtime replacement flow
//! (`newSession` / `switchSession` / `fork` / `importFromJsonl`) runs
//! `teardownForReplacement` -> `teardownCurrent`, which disposes the
//! session's kernel FIRST and then `disposeHostedSubagentRuntimes` - the
//! daemon host's `disposeRlmSubagentRuntimes` runs
//! `closeChildSessions(parentState, "replaced")`. So TS CLOSES the RLM
//! children at a parent replacement: they are archived, aborted, and
//! disposed with the parent runtime, the replacement session's roster
//! starts empty, and the close is a plain stop (no ledger tombstone; the
//! spawn edge and the passive roster row survive).
//!
//! The Rust redesign hosts each child as its own supervisor-owned worker,
//! so the close ports as a signal through the supervisor: the worker's
//! replacement teardown (and `kill`/`shutdown`, TS
//! `closeSessionOnce`'s cascade) stops every tracked child session.
//!
//! Verified end to end against a real supervisor, a real parent worker
//! session whose kernel cell spawns the child through the product
//! `rlm.spawn` surface, and a scripted child worker kept mid-run:
//!
//! 1. `new_session` closes the spawned child: the supervisor roster drops
//!    it, its session file archives, the parent's `get_rlm_children` wire
//!    surface reads empty, and the replacement session's kernel
//!    `rlm.list_subagents()` returns an empty roster.
//!
//! The kernel Python is this checkout's runtime
//! (`eukhe-core/tests/support/kernel_runtime.rs`).

// Pedantic-gate dispositions (fleet-uniform ruling; see this lane's PR for
// the full rationale).
// Stack-resident futures by design on the daemon's hot paths; boxing the
// call sites for a lint tick is a perf regression with zero correctness gain.
#![allow(clippy::large_futures)]
// 64-bit-only targets; the narrowing casts sit at OS boundaries
// (pid/fd/time/size) where the values are bounded by the kernel - the
// dead-guard expect()s would add panic paths where silent wrap was
// deliberate.
#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss
)]
// The fn-length threshold is a style gate, not correctness; the structure
// campaign owns the god-fn splits as a follow-up.
#![allow(clippy::too_many_lines)]
// API-shape opinions, not defects; the surfaces are deliberate.
#![allow(
    clippy::unnecessary_wraps,
    clippy::zero_sized_map_values,
    clippy::struct_excessive_bools,
    clippy::struct_field_names
)]
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

#[path = "support/daemon.rs"]
mod daemon;
#[path = "support/storage.rs"]
mod storage;
use storage::storage_text;
#[path = "support/process.rs"]
mod process;
use daemon::supervisor_command;
use process::Daemon;

fn spawn_supervisor(socket: &Path, agent_dir: &Path) -> Daemon {
    Daemon::spawn_listening(
        supervisor_command(socket, agent_dir)
            // Hermetic agent dir: the ambient environment exports a real
            // agent dir; point every fallback at the test sandbox instead.
            .env("EUKHE_CODING_AGENT_DIR", agent_dir)
            // The probe cell's `agent_message` global is the bundled
            // `agent-message` skill. A cargo-built binary finds bundled skills
            // through its source checkout only while it runs from inside it; a
            // target dir outside the checkout (`CARGO_TARGET_DIR`) would boot
            // the kernel without the skill. Point the package dir at the
            // checkout so the skill resolves wherever the binary was built.
            .env(
                "EUKHE_PACKAGE_DIR",
                Path::new(env!("CARGO_MANIFEST_DIR")).join("../.."),
            )
            // A supervisor killed at teardown must not leak its session workers
            // into later test binaries: the worker's supervisor-lost exit (TS
            // `exitIfSupervisorOrphanedForTooLong`) runs on this short window
            // instead of the 5-minute default.
            .env(
                eukhe_daemon::worker::WORKER_SUPERVISOR_LOST_EXIT_MS_ENV,
                "15000",
            ),
        socket,
        Duration::from_secs(15),
    )
}

#[path = "support/command_client.rs"]
mod command_client;
#[path = "support/rlm_parent.rs"]
mod rlm_parent;
use rlm_parent::{
    await_receipt, create_parent, rlm_children_rows, roster_summaries, run_turn, spawn_cell,
    wait_until, Client,
};

/// The kernel cell of the probe turn: the replacement session's
/// `rlm.list_subagents()` roster, recorded verbatim.
fn roster_cell(receipt: &Path, error_receipt: &Path) -> String {
    format!(
        "import inspect, traceback\ntry:\n    roster = rlm.list_subagents()\n    if inspect.isawaitable(roster):\n        roster = await roster\n    open({receipt:?}, \"w\").write(repr(roster))\n    print(repr(roster))\nexcept Exception:\n    open({error_receipt:?}, \"w\").write(traceback.format_exc())\n    raise",
        receipt = receipt.display().to_string(),
        error_receipt = error_receipt.display().to_string(),
    )
}

/// The probe cell: the restarted parent's roster rows, then a send to the child.
fn probe_cell(list_receipt: &Path, send_receipt: &Path, error_receipt: &Path) -> String {
    format!(
        "import inspect, json, traceback\ntry:\n    roster = rlm.list_subagents()\n    if inspect.isawaitable(roster):\n        roster = await roster\n    rows = [[s.rlm_child_id, s.status, s.active_session_id] for s in roster]\n    open({list:?}, \"w\").write(json.dumps(rows))\n    receipt = await agent_message.send(\"boot-ping\", receiver_role=\"child\", receiver_name=\"kid\")\n    open({send:?}, \"w\").write(json.dumps(receipt))\n    print(rows, receipt)\nexcept Exception:\n    open({error:?}, \"w\").write(traceback.format_exc())\n    raise",
        list = list_receipt.display().to_string(),
        send = send_receipt.display().to_string(),
        error = error_receipt.display().to_string(),
    )
}

/// The child's scripted engine: one held response keeps its task turn
/// running while the replacement fires, so the close lands on a live
/// child (TS closes running children - abort, archive, dispose).
fn write_child_script(dir: &Path) -> PathBuf {
    let script = dir.join("child.json");
    std::fs::write(
        &script,
        json!({ "responses": [ { "text": "kid still working", "delayMs": 30_000 } ] }).to_string(),
    )
    .expect("write child script");
    script
}

/// The parent's faux script whose turns run the spawn/roster cells.
fn write_parent_script(dir: &Path, first_cell: &str, probe_cell: &str) -> PathBuf {
    let script = dir.join("parent.json");
    std::fs::write(
        &script,
        json!({
            "engine": "faux",
            "responses": [
                { "content": [
                    { "type": "toolCall", "name": "python", "arguments": { "code": first_cell } },
                ] },
                { "text": "spawn turn done" },
                { "content": [
                    { "type": "toolCall", "name": "python", "arguments": { "code": probe_cell } },
                ] },
                { "text": "probe turn done" },
            ],
        })
        .to_string(),
    )
    .expect("write parent script");
    script
}

/// `new_session` (TS `AgentSessionRuntime.newSession` ->
/// `teardownForReplacement` -> `teardownCurrent` ->
/// `disposeHostedSubagentRuntimes` -> `closeChildSessions(parent,
/// "replaced")`): a spawned RLM child is supervisor-backed, so the close
/// ports as a stop through the supervisor. The child's observable state
/// after the replacement: gone from the supervisor roster, its session
/// file archived, the parent's wire roster empty, and the replacement
/// session's kernel `rlm.list_subagents()` reading an empty roster.
#[test]
fn new_session_closes_the_spawned_child_and_empties_the_roster() {
    let dir = tempfile::TempDir::new().expect("temp dir");
    let agent_dir = dir.path().join("agent");
    std::fs::create_dir_all(&agent_dir).expect("agent dir");
    let socket = dir.path().join("supervisor.sock");
    let receipts = dir.path().join("receipts");
    std::fs::create_dir_all(&receipts).expect("receipts dir");
    let spawn_receipt = receipts.join("spawn.json");
    let spawn_error = receipts.join("spawn.error");
    let roster_receipt = receipts.join("roster.txt");
    let roster_error = receipts.join("roster.error");

    let child_script = write_child_script(dir.path());
    let parent_script = write_parent_script(
        dir.path(),
        &spawn_cell(&spawn_receipt, &spawn_error),
        &roster_cell(&roster_receipt, &roster_error),
    );
    let _daemon = spawn_supervisor(&socket, &agent_dir);
    let (mut client, hello) = Client::connect(&socket);
    assert_eq!(hello["type"], "daemon_hello");
    let parent = create_parent(
        &mut client,
        dir.path(),
        &parent_script,
        &child_script,
        None,
        "c1",
    );
    let parent_id = parent["activeSessionId"]
        .as_str()
        .or_else(|| parent["id"].as_str())
        .expect("parent active session id")
        .to_string();
    let parent_session_id = parent["sessionId"].as_str().expect("parent session id");

    // Turn 1: the kernel cell spawns the child through the parent's own
    // registry (the `rlm.spawn` host surface).
    run_turn(&mut client, &parent_id, "spawn the kid", "t1");
    let spawned: Value =
        serde_json::from_str(&await_receipt(&spawn_receipt)).expect("spawn receipt json");
    let child_id = spawned["rlm_child_id"]
        .as_str()
        .expect("child id")
        .to_string();
    assert!(
        child_id.starts_with("sub-"),
        "the spawn handle must carry the child id: {spawned}"
    );
    assert!(
        !spawn_error.exists(),
        "the spawn cell failed: {}",
        std::fs::read_to_string(&spawn_error).unwrap_or_default()
    );

    // The child runs: its worker session is resident in the supervisor and
    // tracked in the parent's registry (the surface the close drains).
    let child_row = wait_until(&mut client, Duration::from_mins(1), |client| {
        let rows = rlm_children_rows(client, "g1", &parent_id);
        rows.into_iter()
            .find(|row| row["id"] == json!(child_id) && row["status"] == "running")
    });
    assert_eq!(child_row["sessionName"], "kid");
    let supervisor_row = wait_until(&mut client, Duration::from_secs(30), |client| {
        roster_summaries(client, "l1").into_iter().find(|summary| {
            summary["sessionName"] == json!("kid") && summary["runtimeKind"] == "subagent"
        })
    });
    let child_active_session_id = supervisor_row["activeSessionId"]
        .as_str()
        .expect("child active session id")
        .to_string();

    // The replacement (TS disposes the runtime, then the hosted children).
    client.send_command(
        "n1",
        &json!({ "type": "new_session", "activeSessionId": parent_id }),
    );
    let replaced = client.read_response("n1");
    assert_eq!(replaced["success"], true, "new_session failed: {replaced}");

    // The child's observable state after: closed with the parent.
    wait_until(&mut client, Duration::from_mins(1), |client| {
        let summaries = roster_summaries(client, "l2");
        summaries
            .iter()
            .all(|summary| summary["activeSessionId"] != json!(child_active_session_id))
            .then_some(())
    });
    let rows = rlm_children_rows(&mut client, "g2", &parent_id);
    assert!(
        rows.is_empty(),
        "the replacement session's roster must start empty: {rows:?}"
    );
    // The close is a plain stop (TS `closeSessionOnce("replaced")`
    // archives the child session): the child's session records it. The
    // durable child session is its storage directory
    // (`<child-dir>/<session-id>/`), whose session document carries
    // `archived` after the close.
    let child_storage = {
        let child_dir = agent_dir
            .join("session-artifacts")
            .join(parent_session_id)
            .join(&child_id);
        std::fs::read_dir(&child_dir)
            .expect("child session dir")
            .filter_map(std::result::Result::ok)
            .map(|entry| entry.path())
            .find(|path| path.join("main.jsonl").is_file())
            .expect("one child session storage")
    };
    let child_session = storage_text(&child_storage);
    assert!(
        child_session.contains("\"archived\""),
        "the closed child's session must be archived: {child_session}"
    );

    // The model-facing surface agrees: the replacement session's kernel
    // reads an empty roster.
    run_turn(&mut client, &parent_id, "probe the roster", "t2");
    assert!(
        !roster_error.exists(),
        "the roster cell failed: {}",
        std::fs::read_to_string(&roster_error).unwrap_or_default()
    );
    assert_eq!(
        await_receipt(&roster_receipt),
        "[]",
        "the replacement session must list no children"
    );
}

/// A daemon restart must not lose the parent's RLM children: the
/// reattached parent lists its child again and messaging it wakes the child.
#[test]
fn a_daemon_restart_relists_and_wakes_the_parents_child() {
    restart_relists_child(0, "completed");
}

#[test]
fn a_daemon_restart_marks_a_still_running_child_as_failed() {
    restart_relists_child(30_000, "running");
}

fn restart_relists_child(delay_ms: u64, display_status: &str) {
    let dir = tempfile::TempDir::new().expect("temp dir");
    let agent_dir = dir.path().join("agent");
    std::fs::create_dir_all(&agent_dir).expect("agent dir");
    let socket = dir.path().join("supervisor.sock");
    let receipts = dir.path().join("receipts");
    std::fs::create_dir_all(&receipts).expect("receipts dir");
    let spawn_receipt = receipts.join("spawn.json");
    let spawn_error = receipts.join("spawn.error");
    let list_receipt = receipts.join("list.json");
    let send_receipt = receipts.join("send.json");
    let probe_error = receipts.join("probe.error");

    let child_script = dir.path().join("child.json");
    std::fs::write(
        &child_script,
        json!({ "responses": [ { "text": "kid done", "delayMs": delay_ms } ] }).to_string(),
    )
    .expect("write child script");
    let parent_script = write_parent_script(
        dir.path(),
        &spawn_cell(&spawn_receipt, &spawn_error),
        "pass",
    );
    let mut daemon = spawn_supervisor(&socket, &agent_dir);
    let (mut client, hello) = Client::connect(&socket);
    assert_eq!(hello["type"], "daemon_hello");
    let parent = create_parent(
        &mut client,
        dir.path(),
        &parent_script,
        &child_script,
        None,
        "c1",
    );
    let parent_id = parent["activeSessionId"]
        .as_str()
        .or_else(|| parent["id"].as_str())
        .expect("parent active session id")
        .to_string();
    let parent_session_id = parent["sessionId"].as_str().expect("parent session id");
    let parent_file = parent["sessionFile"]
        .as_str()
        .expect("parent session file")
        .to_string();

    run_turn(&mut client, &parent_id, "spawn the kid", "t1");
    let spawned: Value =
        serde_json::from_str(&await_receipt(&spawn_receipt)).expect("spawn receipt json");
    let child_id = spawned["rlm_child_id"]
        .as_str()
        .expect("child id")
        .to_string();
    assert!(
        !spawn_error.exists(),
        "the spawn cell failed: {}",
        std::fs::read_to_string(&spawn_error).unwrap_or_default()
    );
    let supervisor_row = wait_until(&mut client, Duration::from_secs(30), |client| {
        roster_summaries(client, "l1").into_iter().find(|summary| {
            summary["sessionName"] == json!("kid") && summary["runtimeKind"] == "subagent"
        })
    });
    let child_session_id = supervisor_row["sessionId"]
        .as_str()
        .expect("child session id")
        .to_string();
    // The durable child session is its storage directory
    // (`<child-dir>/<session-id>/`), beside the child's display entry.
    let child_storage = agent_dir
        .join("session-artifacts")
        .join(parent_session_id)
        .join(&child_id)
        .join(&child_session_id);
    let display_file = child_storage.parent().unwrap().join("rlm-subagent.json");
    if delay_ms > 0 {
        wait_until(&mut client, Duration::from_secs(30), |client| {
            let rows = rlm_children_rows(client, "g-running", &parent_id);
            rows.iter()
                .any(|row| row["id"] == child_id && row["status"] == "running")
                .then_some(())
        });
    }
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        let display: Value =
            serde_json::from_slice(&std::fs::read(&display_file).expect("child display file"))
                .expect("child display json");
        if display["status"] == display_status {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "child display never completed: {display}"
        );
        std::thread::sleep(Duration::from_millis(100));
    }

    client.send_command("bye", &json!({ "type": "shutdown" }));
    let deadline = Instant::now() + Duration::from_secs(30);
    while daemon
        .child
        .try_wait()
        .expect("wait for the supervisor exit")
        .is_none()
    {
        assert!(Instant::now() < deadline, "the supervisor never exited");
        std::thread::sleep(Duration::from_millis(50));
    }
    let _daemon = spawn_supervisor(&socket, &agent_dir);
    let (mut client, hello) = Client::connect(&socket);
    assert_eq!(hello["type"], "daemon_hello");

    let probe_script = write_parent_script(
        dir.path(),
        &probe_cell(&list_receipt, &send_receipt, &probe_error),
        "pass",
    );
    let parent = create_parent(
        &mut client,
        dir.path(),
        &probe_script,
        &child_script,
        Some(Path::new(&parent_file)),
        "c2",
    );
    let new_parent_id = parent["activeSessionId"]
        .as_str()
        .or_else(|| parent["id"].as_str())
        .expect("parent active session id")
        .to_string();
    // The restarted parent's watch looks at its child once the session
    // reopens (H5): a child whose run the restart interrupted turns
    // `error` on the parent's roster then. The probe lists after that
    // look, which runs beside the probe turn.
    let relisted = if display_status == "completed" {
        "done"
    } else {
        "error"
    };
    wait_until(&mut client, Duration::from_secs(30), |client| {
        rlm_children_rows(client, "g-relisted", &new_parent_id)
            .iter()
            .any(|row| row["id"] == child_id && row["status"] == relisted)
            .then_some(())
    });

    run_turn(
        &mut client,
        &new_parent_id,
        "probe the restarted roster",
        "t2",
    );
    assert!(
        !probe_error.exists(),
        "the probe cell failed: {}",
        std::fs::read_to_string(&probe_error).unwrap_or_default()
    );
    // (a) relisted
    let rows: Value =
        serde_json::from_str(&await_receipt(&list_receipt)).expect("list receipt json");
    assert_eq!(
        rows,
        json!([[
            child_id,
            if display_status == "completed" {
                "completed"
            } else {
                "error"
            },
            child_session_id
        ]]),
        "the restarted parent must relist its ledger child with its persisted status"
    );
    // (b) send receipt
    let _send: Value =
        serde_json::from_str(&await_receipt(&send_receipt)).expect("send receipt json");
    // (c) wake oracle
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        let content = storage_text(&child_storage);
        if content.contains("boot-ping") {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "the send never woke the child into its session: {content}"
        );
        std::thread::sleep(Duration::from_millis(100));
    }
    // (d) child runtime
    client.send_command(
        "gs",
        &json!({ "type": "get_state", "activeSessionId": child_session_id }),
    );
    let state = client.read_response("gs");
    assert_eq!(state["success"], true, "get_state failed: {state}");
    assert_eq!(state["data"]["rlmChildId"], json!(child_id));
    assert_eq!(state["data"]["rlmDepth"], json!(1));
    assert_eq!(state["data"]["parentSessionPath"], json!(parent_file));
}
