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
    match self.pid {
      Some(pid) => format!("pid {pid}"),
      None => "another process".to_string(),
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
    let kill = match holder_exe
      .and_then(|exe| exe.file_name())
      .map(|name| name.to_string_lossy().to_string())
      .filter(|image| image.chars().all(|c| !c.is_control()))
    {
      Some(image) => format!("  kill {pid} # the holder is {image}"),
      None => format!("  kill {pid}"),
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
  match session_name_of(session_path) {
    Some(name) => format!("Session: {label} ({})", single_line(&name)),
    None => format!("Session: {label}"),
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
  match error.downcast_ref::<SessionAlreadyActiveError>() {
    Some(active) => CommandFailure {
      message: refusal_message(
        &HoldIdentity::from_error(active),
        Some(Path::new(&active.session_path)),
      ),
      error_info: Some(active.error_info()),
    },
    None => CommandFailure::plain(error.to_string()),
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use eukhe_types::daemon::DaemonErrorInfo;

  #[test]
  fn the_thisbuild_refusal_is_exact() {
    let hold = HoldIdentity {
      pid: Some(4242),
      active_session_id: Some("rs01ab".to_string()),
    };
    let message = refusal_for_flavor(
      HolderFlavor::ThisBuild,
      &hold,
      None,
      Some(Path::new("/home/k/.local/bin/eukhe")),
    );
    let expected = "This session is currently open in another instance of Eukhe \
(active in rs01ab) -- another daemon or window of this product holds the file's \
runtime lease.

* Continue where you left off:
  eukhe --daemon-socket <socket> --resume 'rs01ab'
  (<socket> is that instance's daemon socket, from the shell where you started it -- \
that daemon owns this session)

* Take over on this daemon:
  kill 4242 # the holder is eukhe
  Then retry -- the file unlocks when the holder exits.

Session: rs01ab";
    assert_eq!(message, expected);
  }

  #[test]
  fn hostile_values_stay_paste_safe() {
    let hold = HoldIdentity {
      pid: Some(4242),
      active_session_id: Some("evil'; rm -rf ~".to_string()),
    };
    let message = refusal_for_flavor(
      HolderFlavor::ThisBuild,
      &hold,
      None,
      Some(std::path::Path::new("/bin/hold\ner")),
    );
    assert!(
      message.contains("(active in evil'; rm -rf ~)"),
      "the headline still names the id: {message}"
    );
    assert!(
      message.contains("--resume 'evil'\\''; rm -rf ~'"),
      "the id rides as one quoted word: {message}"
    );
    assert!(
      !message.contains("/bin/hold"),
      "the newline image never reaches a command line: {message}"
    );
    assert!(
      message.lines().any(|line| line == "  kill 4242"),
      "the newline image drops the kill annotation entirely: {message}"
    );

    let hold = HoldIdentity {
      pid: None,
      active_session_id: Some("li\nne".to_string()),
    };
    let message = refusal_for_flavor(HolderFlavor::ThisBuild, &hold, None, None);
    assert!(
      message.contains("--resume 'li ne'"),
      "control characters in the id collapse before quoting: {message}"
    );
  }

  #[test]
  fn the_anonymous_refusal_stays_actionable() {
    let hold = HoldIdentity {
      pid: None,
      active_session_id: None,
    };
    let message = refusal_for_flavor(HolderFlavor::AnotherProcess, &hold, None, None);
    assert!(
      message.contains("(active in another process)"),
      "the anonymous holder id renders: {message}"
    );
    assert!(
      message.contains("eukhe shutdown --force"),
      "without a pid the sweep command is the take-over path: {message}"
    );
    assert!(
      !message.contains("--resume"),
      "an anonymous holder claims no continue path: {message}"
    );
  }

  #[test]
  fn the_footer_reads_the_session_name_and_the_path_fallback() {
    let dir = tempfile::TempDir::new().expect("temp dir");
    let file = dir.path().join("session.jsonl");
    std::fs::write(
            &file,
            concat!(
                "{\"type\":\"session\",\"version\":3,\"id\":\"sess01\",\"timestamp\":\"2026-09-24T00:00:00Z\",\"cwd\":\"/w\"}\n",
                "{\"type\":\"session_info\",\"id\":\"e1\",\"timestamp\":\"2026-09-24T00:00:01Z\",\"name\":\"lane work\"}\n"
            ),
        )
        .expect("write session file");
    let hold = HoldIdentity {
      pid: Some(4242),
      active_session_id: Some("ts01ab".to_string()),
    };
    let message = refusal_for_flavor(HolderFlavor::ThisBuild, &hold, Some(&file), None);
    assert!(
      message.ends_with("Session: ts01ab (lane work)"),
      "the footer names the session and its name: {message}"
    );

    let hold = HoldIdentity {
      pid: Some(4242),
      active_session_id: None,
    };
    let message = refusal_for_flavor(HolderFlavor::ThisBuild, &hold, Some(&file), None);
    assert!(
      message.ends_with(&format!("Session: {} (lane work)", file.display())),
      "without a holder id the footer names the file and its name: {message}"
    );

    std::fs::write(
            &file,
            concat!(
                "{\"type\":\"session\",\"version\":3,\"id\":\"sess01\",\"timestamp\":\"2026-09-24T00:00:00Z\",\"cwd\":\"/w\"}\n",
                "{\"type\":\"session_info\",\"id\":\"e1\",\"timestamp\":\"2026-09-24T00:00:01Z\",\"name\":\"lane\\nwork\"}\n"
            ),
        )
        .expect("write session file");
    let hold = HoldIdentity {
      pid: Some(4242),
      active_session_id: Some("ts01ab".to_string()),
    };
    let message = refusal_for_flavor(HolderFlavor::ThisBuild, &hold, Some(&file), None);
    assert!(
      message.ends_with("Session: ts01ab (lane work)"),
      "a newline in the persisted name collapses to one footer line: {message}"
    );
  }

  #[test]
  fn the_holder_classification_matrix() {
    let own = Path::new("/Users/k/.local/bin/eukhe");
    assert_eq!(classify_from(Some(own), Some(own)), HolderFlavor::ThisBuild);
    assert_eq!(
      classify_from(Some(Path::new("/usr/local/bin/eukhe")), Some(own)),
      HolderFlavor::ThisBuild
    );
    assert_eq!(
      classify_from(
        Some(Path::new("/Users/k/.local/bin/eukhe (deleted)")),
        Some(own)
      ),
      HolderFlavor::ThisBuild
    );
    assert_eq!(
      classify_from(
        Some(Path::new("/w/repo/target/release/eukhe-daemon")),
        Some(own)
      ),
      HolderFlavor::ThisBuild
    );
    assert_eq!(
      classify_from(Some(Path::new("/srv/target/bin/less")), Some(own)),
      HolderFlavor::AnotherProcess
    );
    assert_eq!(classify_from(None, Some(own)), HolderFlavor::AnotherProcess);
    assert_eq!(
      classify_from(Some(Path::new("/usr/bin/less")), Some(own)),
      HolderFlavor::AnotherProcess
    );
    assert_eq!(
      classify_from(Some(Path::new("/usr/local/bin/node")), Some(own)),
      HolderFlavor::AnotherProcess
    );
    let dev_own = Path::new("/tmp/build-out/debug/eukhe-daemon");
    assert_eq!(
      classify_from(
        Some(Path::new("/tmp/build-out/debug/deps/hold_refusal_e2e-1a2b")),
        Some(dev_own)
      ),
      HolderFlavor::ThisBuild
    );
    assert_eq!(
      classify_from(
        Some(Path::new("/usr/local/bin/node")),
        Some(Path::new("/usr/local/bin/eukhe-daemon"))
      ),
      HolderFlavor::AnotherProcess
    );
  }

  #[test]
  fn the_create_failure_response_splits_typed_and_untyped() {
    let hold = SessionAlreadyActiveError {
      session_path: "/tmp/s.jsonl".to_string(),
      active_session_id: Some("rs01ab".to_string()),
      owner: "rs01ab".to_string(),
      holder_pid: Some(4242),
    };
    let response =
      crate::protocol::result_response(None, "create", Err(lease_failure(&hold.into())));
    assert!(!response.success);
    assert_eq!(response.command, "create");
    assert_eq!(
      response.error_info,
      Some(DaemonErrorInfo::SessionAlreadyActive {
        session_path: "/tmp/s.jsonl".to_string(),
        active_session_id: Some("rs01ab".to_string()),
      })
    );
    let message = response.error.expect("refusal text");
    assert!(
      message.starts_with("This session is currently open"),
      "{message}"
    );

    let raw = anyhow::anyhow!("corrupt session file");
    let response = crate::protocol::result_response(None, "create", Err(lease_failure(&raw)));
    assert_eq!(response.error.as_deref(), Some("corrupt session file"));
    assert_eq!(response.error_info, None);
  }
}
