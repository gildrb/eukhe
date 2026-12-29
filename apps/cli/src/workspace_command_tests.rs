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
