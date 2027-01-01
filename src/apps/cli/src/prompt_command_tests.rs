use super::*;

#[test]
fn parses_flags() {
  let Ok(PromptRequest::Run(parsed)) = parse_args(&[
    "--model".to_string(),
    "mock/mock-1".to_string(),
    "--json".to_string(),
    "--cwd".to_string(),
    "/w".to_string(),
  ]) else {
    panic!("the flags parse");
  };
  assert_eq!(parsed.model.as_deref(), Some("mock/mock-1"));
  assert_eq!(parsed.cwd.as_deref(), Some("/w"));
  assert!(parsed.json);
  assert_eq!(
    parse_args(&["--bogus".to_string()]),
    Err(ArgumentError::UnknownOption("--bogus".to_string()))
  );
  assert_eq!(
    parse_args(&["--model".to_string()]).map_err(|error| error.to_string()),
    Err("--model requires a value".to_string())
  );
}

#[test]
fn help_request_prints_usage() {
  assert_eq!(run_prompt_command(&["--help".to_string()]), 0);
}

#[test]
fn assembles_the_layered_prompt_for_a_directory() {
  let _env = crate::config::env_lock();
  let dir = tempfile::tempdir().unwrap();
  let (breakdown, errors) = assemble_breakdown(dir.path(), Some("mock/mock-1")).unwrap();
  assert_eq!(errors, [] as [std::string::String; 0]);
  // The chat memory layer leads (`OptChat` sec. 7.2), then the harness.
  assert!(breakdown
    .assembled
    .starts_with(&eukhe_core::session::memory::memory_system_layer()));
  assert!(breakdown.assembled.contains("\n\n# eukhe harness\n"));
  assert!(breakdown
    .assembled
    .contains("Recursive agent depth: 0 (root)"));
  assert!(breakdown
    .assembled
    .ends_with(&format!("Working directory: {}", dir.path().display())));
  // Every static segment sits inside the cached prefix.
  for segment in &breakdown.segments {
    let inside = breakdown
      .assembled
      .find(&segment.text)
      .is_some_and(|at| at < breakdown.cached_prefix_len);
    assert_eq!(
      inside,
      segment.kind == eukhe_core::session::prompts::SegmentKind::Static,
      "segment {} on the wrong side of the cache boundary",
      segment.name
    );
  }
}

#[test]
fn root_prompt_tools_come_from_the_root_roster() {
  let tools = eukhe_core::session::root_prompt_tools();
  for expected in ["python", "zoom", "date"] {
    assert!(
      tools.iter().any(|tool| tool == expected),
      "missing {expected} in {tools:?}"
    );
  }
}
