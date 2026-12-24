//! Tern handoff: inside a Tern pane, interactive `eukhe` hands the terminal
//! to `eukhe-tern`, the native Tern frontend. Tern names itself with
//! `TERM_PROGRAM=tern`; `TERN_TSP=0` (as `tern plain eukhe` sets) keeps the
//! terminal UI, the same switch that selects omp's terminal interface.

use std::io::IsTerminal;
use std::path::PathBuf;
use std::process::Command;

/// The frontend binary Tern runs for Eukhe.
const FRONTEND: &str = "eukhe-tern";

/// Hands the terminal to `eukhe-tern` and returns its exit code; `None` when
/// this is not a Tern pane, the frontend is unavailable, or it could not be
/// started, so the caller runs the terminal UI.
pub(crate) fn handoff(args: &[String]) -> Option<i32> {
    if !inside_tern() {
        return None;
    }
    let frontend = locate_frontend()?;
    let mut command = Command::new(&frontend);
    command
        .args(args)
        .env("EUKHE_TERN_ACTIVE", "1")
        .env("EUKHE_BIN", std::env::current_exe().ok()?);
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt as _;
        let error = command.exec();
        eprintln!(
            "Warning: could not start {}: {error}; using the terminal interface",
            frontend.display()
        );
        None
    }
    #[cfg(not(unix))]
    {
        match command.status() {
            Ok(status) => Some(status.code().unwrap_or(1)),
            Err(error) => {
                eprintln!(
                    "Warning: could not start {}: {error}; using the terminal interface",
                    frontend.display()
                );
                None
            }
        }
    }
}

/// Whether this is an interactive Tern pane that can draw native surfaces.
fn inside_tern() -> bool {
    std::env::var("TERN_TSP").as_deref() != Ok("0")
        && std::env::var("TERM_PROGRAM").is_ok_and(|value| value.eq_ignore_ascii_case("tern"))
        && std::io::stdout().is_terminal()
}

/// `EUKHE_TERN_BIN`, else `eukhe-tern` beside this binary, else the one on
/// `PATH`.
fn locate_frontend() -> Option<PathBuf> {
    if let Some(explicit) = std::env::var_os("EUKHE_TERN_BIN").filter(|path| !path.is_empty()) {
        let path = PathBuf::from(explicit);
        if path.is_file() {
            return Some(path);
        }
    }
    let names = frontend_names();
    if let Some(dir) = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(PathBuf::from))
    {
        if let Some(found) = names
            .iter()
            .map(|name| dir.join(name))
            .find(|path| path.is_file())
        {
            return Some(found);
        }
    }
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .flat_map(|dir| names.iter().map(move |name| dir.join(name)))
        .find(|candidate| candidate.is_file())
}

fn frontend_names() -> &'static [&'static str] {
    if cfg!(windows) {
        &["eukhe-tern.exe"]
    } else {
        &[FRONTEND]
    }
}
