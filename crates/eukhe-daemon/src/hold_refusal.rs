use crate::lease::SessionAlreadyActiveError;
use crate::protocol::CommandFailure;
use std::path::Path;

/// The live holder of a refused session file, as the lease record names
/// it: the process identity (pid) and, when the holder recorded one, its
/// active session id. Both the daemon's typed lease rejection and the
/// CLI's read-only lease probe reduce to this shape before rendering.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HoldIdentity {
  pub pid: Option<u32>,
  pub active_session_id: Option<String>,
}

impl HoldIdentity {
  /// From the typed lease rejection (the create/open failure the
  /// worker raises against a live foreign owner).
  fn from_error(error: &SessionAlreadyActiveError) -> Self {
    Self {
      pid: error.holder_pid,
      active_session_id: error.active_session_id.clone(),
    }
  }

  /// The holder identity the refusal names: the holder's active session
  /// id when it recorded one, else the pid, else the anonymous fallback.
  fn holder_id(&self) -> String {
    if let Some(id) = self
      .active_session_id
      .as_deref()
      .filter(|id| !id.is_empty())
    {
      return single_line(id);
    }
    if let Some(pid) = self.pid {
      format!("pid {pid}")
    } else {
      "another process".to_string()
    }
  }
}

/// Whether a live holder's process image is Eukhe. The classification is
/// a claim about *what to tell the user*, not a security boundary: it errs
/// toward the generic wording whenever the executable cannot be resolved
/// or does not match a known shape.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HolderFlavor {
  /// Eukhe (another window or daemon of the same binary, an installed
  /// `eukhe` binary, or a cargo dev build).
  ThisBuild,
  /// A process the classifier cannot name.
  AnotherProcess,
}

/// Resolve a live holder's process image, classified: the pid maps to
/// the executable (best-effort, the liveness-probe contract), which names
/// the flavor and the take-over line's what-you-are-killing annotation.
/// `None` (unresolvable) classifies anonymously and resolves no
/// executable.
fn holder_process(pid: Option<u32>) -> (HolderFlavor, Option<std::path::PathBuf>) {
  let exe = pid
    .and_then(eukhe_types::platform::process::process_executable_path)
    .map(|path| path.canonicalize().unwrap_or(path));
  let own = std::env::current_exe()
    .ok()
    .map(|path| path.canonicalize().unwrap_or(path));
  let flavor = classify_from(exe.as_deref(), own.as_deref());
  (flavor, exe)
}

/// The classification core, factored for tests: `exe` is the holder's
/// resolved process image, `own_exe` this process's own. The path checks
/// match whole path COMPONENTS (no raw substrings): an arbitrary parent
/// directory named `target` is no evidence.
fn classify_from(exe: Option<&Path>, own_exe: Option<&Path>) -> HolderFlavor {
  let Some(exe) = exe else {
    return HolderFlavor::AnotherProcess;
  };
  if let Some(own) = own_exe {
    if exe == own || in_own_cargo_profile(exe, own) {
      return HolderFlavor::ThisBuild;
    }
  }
  let components: Vec<String> = exe
    .components()
    .map(|component| component.as_os_str().to_string_lossy().to_lowercase())
    .collect();
  let name = components
    .last()
    .map_or_default(|last| last.trim_end_matches(" (deleted)"));
  if name == "eukhe" {
    return HolderFlavor::ThisBuild;
  }
  if let Some(index) = components
    .iter()
    .position(|component| component == "target")
  {
    let profile = components.get(index + 1).map_or_default(String::as_str);
    if matches!(profile, "debug" | "release" | "bench" | "test") {
      return HolderFlavor::ThisBuild;
    }
  }
  HolderFlavor::AnotherProcess
}

/// Whether `exe` lies under the cargo profile directory this process runs
/// from: a build under a custom `CARGO_TARGET_DIR` has no `target`
/// component, but its binaries (the daemon in `<dir>/<profile>/`, a test
/// or example in `<dir>/<profile>/deps/`) share the profile directory.
fn in_own_cargo_profile(exe: &Path, own: &Path) -> bool {
  let Some(profile_dir) = own.parent() else {
    return false;
  };
  let is_profile = profile_dir
    .file_name()
    .map(|name| name.to_string_lossy().to_lowercase())
    .is_some_and(|name| matches!(name.as_str(), "debug" | "release" | "bench" | "test"));
  is_profile && exe.starts_with(profile_dir)
}

/// The user-facing refusal for a session file a live foreign process
/// holds: the holder's pid is resolved and classified live, then rendered
/// with the session's identity (the footer grounds the message in what
/// the picker names). `session_path` is the refused file (the name probe
/// is best-effort: an unreadable file renders without the name, never
/// fails the refusal).
#[must_use]
pub fn refusal_message(hold: &HoldIdentity, session_path: Option<&Path>) -> String {
  let (flavor, holder_exe) = holder_process(hold.pid);
  refusal_for_flavor(flavor, hold, session_path, holder_exe.as_deref())
}

/// The holder's recorded identity for the footer: its active session id,
/// else the file path the picker names.
fn session_label(hold: &HoldIdentity, session_path: Option<&Path>) -> String {
  if let Some(id) = hold
    .active_session_id
    .as_deref()
    .filter(|id| !id.is_empty())
  {
    return single_line(id);
  }
  session_path.map_or_else(
    || "this session".to_string(),
    |path| path.display().to_string(),
  )
}

/// The session's name from its durable file, for the footer (best-effort:
/// the lease is held, but reading the file for its name never fails the
/// refusal). A bounded-cost scan, not a full load: the refusal fires
/// while the holder is live and the file may be large or still growing,
/// so this reads line by line (constant memory) and parses only the
/// `session_info` candidates -- the latest one wins, exactly like
/// `SessionFile::session_name`.
fn session_name_of(session_path: Option<&Path>) -> Option<String> {
  use std::io::BufRead;
  let path = session_path?;
  let file = std::fs::File::open(path).ok()?;
  let mut name = None;
  for line in std::io::BufReader::new(file).lines() {
    let Ok(line) = line else {
      break;
    };
    if !line.contains("\"session_info\"") {
      continue;
    }
    let Ok(value) = serde_json::from_str::<serde_json::Value>(&line) else {
      continue;
    };
    if value.get("type").and_then(serde_json::Value::as_str) != Some("session_info") {
      continue;
    }
    if let Some(found) = value.get("name").and_then(serde_json::Value::as_str) {
      let trimmed = found.trim();
      if !trimmed.is_empty() {
        name = Some(trimmed.to_string());
      }
    }
  }
  name
}

/// One paste-safe line: control characters (a session id from a hostile
/// lease could carry newlines) collapse to spaces, so no interpolated
/// value can ever re-flow the refusal's structure.
fn single_line(value: &str) -> String {
  value
    .chars()
    .map(|c| if c.is_control() { ' ' } else { c })
    .collect()
}

/// A single-quoted shell word: the recorded id cannot break out of the
/// argument (the one character a quoted word cannot hold, the quote
/// itself, is re-quoted as `'\''`), so pasting the command always runs
/// `--resume` with exactly the id the lease recorded.
fn shell_quote(value: &str) -> String {
  format!("'{}'", value.replace('\'', "'\\''"))
}

/// The take-over option: kill the holder and retry. With a resolved pid
/// the `kill` is the surgical command; without one the state-root sweep
/// (`eukhe shutdown --force`, which stops every daemon it discovers) is
/// the honest fallback.
fn take_over_lines(hold: &HoldIdentity, holder_exe: Option<&Path>) -> Vec<String> {
  let mut lines = vec!["* Take over on this daemon:".to_string()];
  if let Some(pid) = hold.pid {
    let kill = if let Some(image) = holder_exe
      .and_then(|exe| exe.file_name())
      .map(|name| name.to_string_lossy().to_string())
      .filter(|image| image.chars().all(|c| !c.is_control()))
    {
      format!("  kill {pid} # the holder is {image}")
    } else {
      format!("  kill {pid}")
    };
    lines.push(kill);
    lines.push("  Then retry -- the file unlocks when the holder exits.".to_string());
  } else {
    lines.push("  eukhe shutdown --force".to_string());
    lines.push("  Then retry -- it stops every daemon in the state root.".to_string());
  }
  lines
}

/// The footer: the session's id (or file path) with its name, the same
/// identity the session picker shows.
fn session_footer(hold: &HoldIdentity, session_path: Option<&Path>) -> String {
  let label = session_label(hold, session_path);
  if let Some(name) = session_name_of(session_path) {
    format!("Session: {label} ({})", single_line(&name))
  } else {
    format!("Session: {label}")
  }
}

/// The refusal text for a classified holder: what happened (the
/// classified headline), then the paths out with copy-pasteable commands
/// (operator-directed): continue on the holder's daemon, or take the
/// session over on this daemon. Eukhe holders point at the other daemon's
/// socket (the `--daemon-socket` flag connects to it), and an anonymous
/// holder claims nothing. Split from [`refusal_message`] so the exact
/// wording stays testable against a synthetic classification, not a live
/// foreign process.
#[must_use]
pub fn refusal_for_flavor(
  flavor: HolderFlavor,
  hold: &HoldIdentity,
  session_path: Option<&Path>,
  holder_exe: Option<&Path>,
) -> String {
  let holder_id = hold.holder_id();
  let id = hold
    .active_session_id
    .as_deref()
    .filter(|id| !id.is_empty());
  let mut lines = Vec::new();
  match flavor {
    HolderFlavor::ThisBuild => {
      lines.push(format!(
        "This session is currently open in another instance of Eukhe \
(active in {holder_id}) -- another daemon or window of this product holds the file's \
runtime lease."
      ));
      lines.push(String::new());
      lines.push("* Continue where you left off:".to_string());
      if let Some(id) = id {
        lines.push(format!(
          "  eukhe --daemon-socket <socket> --resume {}",
          shell_quote(&single_line(id))
        ));
        lines.push(
          "  (<socket> is that instance's daemon socket, from the shell where \
you started it -- that daemon owns this session)"
            .to_string(),
        );
      } else {
        lines.push("  eukhe --resume".to_string());
        lines.push(
          "  (switch to the window or shell where that instance is running -- its \
daemon owns this session)"
            .to_string(),
        );
      }
      lines.push(String::new());
      lines.extend(take_over_lines(hold, holder_exe));
    }
    HolderFlavor::AnotherProcess => {
      lines.push(format!(
        "This session is currently open in another process \
(active in {holder_id}) -- a live process this daemon does not host holds the file's \
runtime lease."
      ));
      lines.push(String::new());
      lines.extend(take_over_lines(hold, holder_exe));
    }
  }
  lines.push(String::new());
  lines.push(session_footer(hold, session_path));
  lines.join("\n")
}

/// A runtime lease refusal: the typed
/// rejection answers with the user-facing refusal and its wire info
/// (`session_already_active`, the TS `serializeDaemonError` shape); any
/// other create failure keeps its raw error text.
pub(crate) fn lease_failure(error: &anyhow::Error) -> CommandFailure {
  if let Some(active) = error.downcast_ref::<SessionAlreadyActiveError>() {
    CommandFailure {
      message: refusal_message(
        &HoldIdentity::from_error(active),
        Some(Path::new(&active.session_path)),
      ),
      error_info: Some(active.error_info()),
    }
  } else {
    CommandFailure::plain(error.to_string())
  }
}

#[cfg(test)]
#[path = "hold_refusal_tests.rs"]
mod tests;
