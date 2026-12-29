#![allow(dead_code)] // each including test binary uses its own subset

use std::path::Path;
use std::process::{Command, Stdio};

#[path = "../../../../engine/agent/tests/support/kernel_runtime.rs"]
pub mod kernel_runtime;

pub fn daemon_command() -> Command {
  let mut command = Command::new(env!("CARGO_BIN_EXE_eukhe-daemon"));
  daemon_env(&mut command);
  command
}

pub fn daemon_env(command: &mut Command) -> &mut Command {
  command.env("EUKHE_KERNEL_PYTHON", kernel_runtime::kernel_python())
}

pub fn supervisor_command(socket: &Path, agent_dir: &Path) -> Command {
  let mut command = daemon_command();
  supervisor_args(&mut command, socket, agent_dir);
  command
}

pub fn supervisor_args<'a>(
  command: &'a mut Command,
  socket: &Path,
  agent_dir: &Path,
) -> &'a mut Command {
  command
    .arg("supervisor")
    .arg("--socket")
    .arg(socket)
    .arg("--agent-dir")
    .arg(agent_dir)
    .stdin(Stdio::null())
    .stdout(Stdio::null())
    .stderr(Stdio::null())
}
