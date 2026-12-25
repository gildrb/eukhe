use crate::lease::SessionAlreadyActiveError;
use crate::protocol::CommandFailure;
use std::path::Path;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HoldIdentity {
  pub pid: Option<u32>,
  pub active_session_id: Option<String>,
}

impl HoldIdentity {
  fn from_error(error: &SessionAlreadyActiveError) -> Self {
    Self {
      pid: error.holder_pid,
      active_session_id: error.active_session_id.clone(),
    }
  }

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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HolderFlavor {
  ThisBuild,
  AnotherProcess,
}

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

#[must_use]
pub fn refusal_message(hold: &HoldIdentity, session_path: Option<&Path>) -> String {
  let (flavor, holder_exe) = holder_process(hold.pid);
  refusal_for_flavor(flavor, hold, session_path, holder_exe.as_deref())
}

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

fn single_line(value: &str) -> String {
  value
    .chars()
    .map(|c| if c.is_control() { ' ' } else { c })
    .collect()
}

fn shell_quote(value: &str) -> String {
  format!("'{}'", value.replace('\'', "'\\''"))
}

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

fn session_footer(hold: &HoldIdentity, session_path: Option<&Path>) -> String {
  let label = session_label(hold, session_path);
  if let Some(name) = session_name_of(session_path) {
    format!("Session: {label} ({})", single_line(&name))
  } else {
    format!("Session: {label}")
  }
}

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
