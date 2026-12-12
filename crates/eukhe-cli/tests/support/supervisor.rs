use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::time::Duration;

use super::eukhe::{daemon_mode_args, eukhe_command};
use super::process::Daemon;

pub(super) struct Supervisor(pub(super) Daemon);

/// Stop by protocol; the inner `Daemon` guard then stops the supervisor and
/// its workers (a failing test must not leak worker processes).
impl Drop for Supervisor {
    fn drop(&mut self) {
        graceful_shutdown(&self.0.socket);
        let _ = std::fs::remove_file(&self.0.socket);
    }
}

/// Stop the daemon on `socket` by protocol; kill the child when it fails.
fn graceful_shutdown(socket: &Path) {
    let Ok(stream) = eukhe_types::platform::transport::connect_std(socket) else {
        return;
    };
    let Ok(write_half) = stream.try_clone() else {
        return;
    };
    let mut reader = BufReader::new(stream);
    let mut writer = write_half;
    let mut hello = String::new();
    let _ = reader.read_line(&mut hello); // daemon_hello
    let command = serde_json::json!({
        "type": "command",
        "id": "test-shutdown",
        "protocol": { "name": "eukhe.daemon", "version": 7 },
        "command": { "type": "shutdown" },
    });
    let Ok(mut line) = serde_json::to_string(&command) else {
        return;
    };
    line.push('\n');
    if writer.write_all(line.as_bytes()).is_err() {
        return;
    }
    let _ = writer.flush();
    let _ = reader
        .get_ref()
        .set_read_timeout(Some(Duration::from_secs(5)));
    let mut response = String::new();
    let _ = reader.read_line(&mut response);
}

pub(super) fn spawn_supervisor(dir: &Path) -> Supervisor {
    let socket = dir.join("daemon.sock");
    let agent_dir = dir.join("agent");
    std::fs::create_dir_all(&agent_dir).expect("agent dir");
    let mut command = eukhe_command();
    daemon_mode_args(&mut command, &socket, &agent_dir)
        .env_remove("EUKHE_SESSION_DIR")
        .env_remove("EUKHE_CODING_AGENT_SESSION_DIR");
    Supervisor(Daemon::spawn_bound(
        &mut command,
        &socket,
        Duration::from_secs(15),
    ))
}
