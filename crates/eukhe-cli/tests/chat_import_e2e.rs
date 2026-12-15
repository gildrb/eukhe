//! `eukhe chat import sessions` opens the chat memory in-process: it imports
//! the sessions without starting or replacing a daemon.

use std::process::Stdio;

#[path = "support/eukhe.rs"]
mod eukhe;
use eukhe::eukhe_command;

#[test]
fn chat_import_does_not_start_a_daemon() {
    let dir = tempfile::tempdir().expect("temp dir");
    let agent_dir = dir.path().join("agent");
    let sessions = dir.path().join("sessions");
    std::fs::create_dir_all(&sessions).expect("sessions dir");
    std::fs::write(
        sessions.join("one.jsonl"),
        [
            r#"{"type":"session","timestamp":"2026-10-01T10:00:00.000Z","rlmDepth":0}"#,
            r#"{"type":"message","timestamp":"2026-10-01T10:00:01.000Z","message":{"role":"user","content":[{"type":"text","text":"fix the bug"}]}}"#,
            r#"{"type":"message","timestamp":"2026-10-01T10:00:02.000Z","message":{"role":"assistant","content":[{"type":"text","text":"fixed in a.rs"}]}}"#,
        ]
        .join("\n"),
    )
    .expect("write session");
    let socket = dir.path().join("daemon.sock");
    let output = eukhe_command()
        .args(["chat", "import", "sessions"])
        .arg(&sessions)
        .current_dir(dir.path())
        .env_clear()
        .env("HOME", dir.path())
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .env("EUKHE_CODING_AGENT_DIR", &agent_dir)
        .env("EUKHE_DAEMON_SOCKET", &socket)
        .env("EUKHE_KERNEL_DIR", dir.path().join("kernel"))
        .env("EUKHE_OFFLINE", "1")
        .stdin(Stdio::null())
        .output()
        .expect("run eukhe chat import");
    assert_eq!(
        (
            output.status.code(),
            String::from_utf8_lossy(&output.stdout).into_owned(),
            String::from_utf8_lossy(&output.stderr).into_owned(),
        ),
        (
            Some(0),
            "Imported 2 messages from 1 sessions (0 skipped)\n".to_string(),
            String::new(),
        )
    );
    assert!(!socket.exists(), "chat import must not start a daemon");
}
