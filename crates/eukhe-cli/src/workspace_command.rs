use std::path::PathBuf;

use anyhow::Result;
use eukhe_jj as jj;

use crate::command_registry::{child_names, find_command_suggestion};
use crate::public_command::{block_on, fail, run_parsed};

/// The parsed `eukhe workspace` invocation.
#[derive(Debug, Clone, PartialEq, Eq)]
enum WorkspaceCommand {
  /// Create a checkout `name` at `destination` (default: beside the repo).
  Add {
    name: String,
    destination: Option<PathBuf>,
  },
  /// List the repository's workspaces.
  List,
  /// Snapshot the current workspace and list what changed.
  Status,
  /// Merge workspace `source` into the current workspace.
  Merge { source: String },
  /// Undo the repository's last operation.
  Undo,
  /// Forget workspace `name` and delete its directory.
  Remove { name: String },
}

/// Why the `workspace` arguments do not parse.
#[derive(Debug, PartialEq, Eq, thiserror::Error)]
enum WorkspaceUsageError {
  #[error("Missing workspace command.")]
  Missing,
  #[error("Unknown workspace command: {word}{}", .suggestion.map_or_else(String::new, |name| format!(" (did you mean \"{name}\")?")))]
  Unknown {
    word: String,
    suggestion: Option<&'static str>,
  },
  #[error("workspace {command} takes no arguments")]
  TakesNoArguments { command: &'static str },
  #[error("workspace {command} needs a name")]
  MissingName { command: &'static str },
  #[error("Unexpected argument: {0}")]
  Extra(String),
  #[error("Unknown option: {0}")]
  UnknownOption(String),
  #[error("--path needs a directory")]
  MissingPath,
}

fn parse_add(args: &[String]) -> std::result::Result<WorkspaceCommand, WorkspaceUsageError> {
  let mut name = None;
  let mut destination = None;
  let mut rest = args.iter();
  while let Some(arg) = rest.next() {
    let path_value = match arg.as_str() {
      "--path" => Some(
        rest
          .next()
          .ok_or(WorkspaceUsageError::MissingPath)?
          .as_str(),
      ),
      option => option.strip_prefix("--path="),
    };
    if let Some(value) = path_value {
      if value.is_empty() {
        return Err(WorkspaceUsageError::MissingPath);
      }
      destination = Some(PathBuf::from(value));
    } else if arg.starts_with('-') {
      return Err(WorkspaceUsageError::UnknownOption(arg.clone()));
    } else if name.is_none() {
      name = Some(arg.clone());
    } else {
      return Err(WorkspaceUsageError::Extra(arg.clone()));
    }
  }
  let name = name.ok_or(WorkspaceUsageError::MissingName { command: "add" })?;
  Ok(WorkspaceCommand::Add { name, destination })
}

fn no_arguments(
  args: &[String],
  command: WorkspaceCommand,
  name: &'static str,
) -> std::result::Result<WorkspaceCommand, WorkspaceUsageError> {
  if args.is_empty() {
    Ok(command)
  } else {
    Err(WorkspaceUsageError::TakesNoArguments { command: name })
  }
}

fn single_name(
  args: &[String],
  name: &'static str,
  build: impl FnOnce(String) -> WorkspaceCommand,
) -> std::result::Result<WorkspaceCommand, WorkspaceUsageError> {
  let Some(operand) = args.first() else {
    return Err(WorkspaceUsageError::MissingName { command: name });
  };
  if operand.starts_with('-') {
    return Err(WorkspaceUsageError::UnknownOption(operand.clone()));
  }
  if let Some(extra) = args.get(1) {
    return Err(WorkspaceUsageError::Extra(extra.clone()));
  }
  Ok(build(operand.clone()))
}

fn parse(args: &[String]) -> std::result::Result<WorkspaceCommand, WorkspaceUsageError> {
  let (verb, rest) = args.split_first().ok_or(WorkspaceUsageError::Missing)?;
  match verb.as_str() {
    "add" => parse_add(rest),
    "list" => no_arguments(rest, WorkspaceCommand::List, "list"),
    "status" => no_arguments(rest, WorkspaceCommand::Status, "status"),
    "undo" => no_arguments(rest, WorkspaceCommand::Undo, "undo"),
    "merge" => single_name(rest, "merge", |source| WorkspaceCommand::Merge { source }),
    "remove" => single_name(rest, "remove", |name| WorkspaceCommand::Remove { name }),
    word => Err(WorkspaceUsageError::Unknown {
      word: word.to_owned(),
      suggestion: find_command_suggestion(word, &child_names(&["workspace"])),
    }),
  }
}

/// Run `eukhe workspace ...`; the process exit code.
pub(crate) fn run_workspace_command(args: &[String]) -> i32 {
  run_parsed("workspace", parse(args), run)
}

fn run(command: WorkspaceCommand) -> i32 {
  let cwd = match std::env::current_dir() {
    Ok(cwd) => cwd,
    Err(error) => return fail(format!("reading the working directory: {error}")),
  };
  match block_on(execute(cwd, command)) {
    Ok(Ok(())) => 0,
    Ok(Err(error)) => fail(error),
    Err(error) => fail(format!("cannot start the async runtime: {error}")),
  }
}

async fn execute(cwd: PathBuf, command: WorkspaceCommand) -> Result<()> {
  match command {
    WorkspaceCommand::Add { name, destination } => {
      let added = jj::add(&cwd, &name, destination.as_deref()).await?;
      println!("workspace {} at {}", added.name, added.path.display());
    }
    WorkspaceCommand::List => {
      for entry in jj::list(&cwd).await? {
        let mark = if entry.current { '*' } else { ' ' };
        let path = entry
          .path
          .as_deref()
          .map_or_else(|| "-".to_owned(), |path| path.display().to_string());
        println!("{mark} {} {} {path}", entry.name, entry.commit);
      }
    }
    WorkspaceCommand::Status => {
      let status = jj::status(&cwd).await?;
      for path in &status.changes {
        println!("changed {}", path.display());
      }
      for path in &status.conflicts {
        println!("conflict {}", path.display());
      }
      if status.changes.is_empty() && status.conflicts.is_empty() {
        println!("no changes in workspace {}", status.workspace);
      }
    }
    WorkspaceCommand::Merge { source } => {
      let merged = jj::merge(&cwd, &source).await?;
      println!("merged workspace {} into {}", merged.source, merged.target);
      for path in &merged.changes {
        println!("changed {}", path.display());
      }
      for path in &merged.conflicts {
        println!("conflict {} (markers in the file)", path.display());
      }
    }
    WorkspaceCommand::Undo => {
      let undone = jj::undo(&cwd).await?;
      let mut message = format!(
        "undid {} (restored {}); updated {}",
        undone.undone,
        undone.restored,
        undone.workspaces.join(", ")
      );
      if !undone.kept.is_empty() {
        message.push_str("; kept local edits in ");
        message.push_str(&undone.kept.join(", "));
      }
      if !undone.removed.is_empty() {
        message.push_str("; removed ");
        message.push_str(&undone.removed.join(", "));
      }
      println!("{message}");
    }
    WorkspaceCommand::Remove { name } => match jj::remove(&cwd, &name).await?.path {
      Some(path) => println!("removed {name} at {}", path.display()),
      None => println!("forgot {name} (no directory)"),
    },
  }
  Ok(())
}

#[cfg(test)]
mod tests {
  use super::{parse, WorkspaceCommand, WorkspaceUsageError};

  fn args(words: &[&str]) -> Vec<String> {
    words.iter().map(|word| (*word).to_owned()).collect()
  }

  #[test]
  fn parses_every_workspace_verb() {
    assert_eq!(
      parse(&args(&["add", "agent"])),
      Ok(WorkspaceCommand::Add {
        name: "agent".to_owned(),
        destination: None,
      })
    );
    assert_eq!(
      parse(&args(&["add", "agent", "--path", "../agent-dir"])),
      Ok(WorkspaceCommand::Add {
        name: "agent".to_owned(),
        destination: Some("../agent-dir".into()),
      })
    );
    assert_eq!(
      parse(&args(&["add", "agent", "--path=../agent-dir"])),
      Ok(WorkspaceCommand::Add {
        name: "agent".to_owned(),
        destination: Some("../agent-dir".into()),
      })
    );
    assert_eq!(parse(&args(&["list"])), Ok(WorkspaceCommand::List));
    assert_eq!(parse(&args(&["status"])), Ok(WorkspaceCommand::Status));
    assert_eq!(
      parse(&args(&["merge", "agent"])),
      Ok(WorkspaceCommand::Merge {
        source: "agent".to_owned(),
      })
    );
    assert_eq!(parse(&args(&["undo"])), Ok(WorkspaceCommand::Undo));
    assert_eq!(
      parse(&args(&["remove", "agent"])),
      Ok(WorkspaceCommand::Remove {
        name: "agent".to_owned(),
      })
    );
  }

  #[test]
  fn refuses_missing_unknown_and_extra_arguments() {
    assert_eq!(parse(&[]), Err(WorkspaceUsageError::Missing));
    assert!(matches!(
      parse(&args(&["lst"])),
      Err(WorkspaceUsageError::Unknown { ref suggestion, .. }) if suggestion == &Some("list")
    ));
    assert!(matches!(
      parse(&args(&["add"])),
      Err(WorkspaceUsageError::MissingName { command: "add" })
    ));
    assert!(matches!(
      parse(&args(&["add", "agent", "--path"])),
      Err(WorkspaceUsageError::MissingPath)
    ));
    assert!(matches!(
      parse(&args(&["add", "agent", "--verbose"])),
      Err(WorkspaceUsageError::UnknownOption(_))
    ));
    assert!(matches!(
      parse(&args(&["add", "agent", "other"])),
      Err(WorkspaceUsageError::Extra(_))
    ));
    assert!(matches!(
      parse(&args(&["status", "--json"])),
      Err(WorkspaceUsageError::TakesNoArguments { command: "status" })
    ));
    assert!(matches!(
      parse(&args(&["remove"])),
      Err(WorkspaceUsageError::MissingName { command: "remove" })
    ));
  }
}
