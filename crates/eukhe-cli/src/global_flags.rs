use std::collections::HashSet;

pub const GLOBAL_VALUE_FLAGS: [&str; 31] = [
  "--mode",
  "--daemon-socket",
  "--provider",
  "--model",
  "--api-key",
  "--cwd",
  "--system-prompt",
  "--append-system-prompt",
  "--system-prompt-file",
  "--append-system-prompt-file",
  "--fork",
  "--session-dir",
  "--models",
  "--thinking",
  "--skill",
  "--prompt-template",
  "--theme",
  "--autonomous-gate",
  "--autonomous-gate-retries",
  "--autonomous-gate-timeout-ms",
  "--autonomous-max-continuations",
  "--autonomous-max-turns",
  "--autonomous-max-tokens",
  "--autonomous-timeout-ms",
  "--wait-limit-ms",
  "--budget-cost",
  "--budget-tokens",
  "--budget-time",
  "--budget-tool-calls",
  "--budget-calls",
  "--budget-requests",
];

pub(crate) fn accepts_value(flag: &str, value: &str) -> bool {
  value != "--"
    && match flag {
      "--system-prompt" | "--append-system-prompt" => true,
      "--goal" | "--autonomous-gate" | "--accept-cmd" | "--accept-judge" | "--accept-evidence" => {
        !value.starts_with("--")
      }
      _ => !value.starts_with('-'),
    }
}

pub(crate) fn is_selector(word: &str) -> bool {
  !word.starts_with(['-', '@'])
}

pub(crate) fn is_print_message(word: &str) -> bool {
  is_selector(word) || word.starts_with("---")
}

pub const PROMPT_RUN_FLAGS: [&str; 6] = [
  "--print",
  "-p",
  "--system-prompt",
  "--append-system-prompt",
  "--system-prompt-file",
  "--append-system-prompt-file",
];

const GLOBAL_BOOLEAN_FLAGS: [&str; 14] = [
  "--help",
  "--version",
  "--continue",
  "--no-session",
  "--no-skills",
  "--no-prompt-templates",
  "--no-themes",
  "--no-context-files",
  "--auto",
  "--autonomous",
  "--verbose",
  "--offline",
  "--studio",
  "--tui",
];

fn consumes_following_token(args: &[String], index: usize) -> bool {
  let Some(next) = args.get(index + 1) else {
    return false;
  };
  let arg = args[index].as_str();
  if GLOBAL_VALUE_FLAGS.contains(&arg) {
    return accepts_value(arg, next);
  }
  if arg == "--resume" || arg == "-r" {
    return is_selector(next);
  }
  if arg == "--print" || arg == "-p" {
    return is_print_message(next);
  }
  arg.starts_with("--")
    && !arg.contains('=')
    && !GLOBAL_BOOLEAN_FLAGS.contains(&arg)
    && is_selector(next)
}

fn command_position(args: &[String]) -> Option<usize> {
  let mut index = 0;
  while let Some(arg) = args.get(index) {
    if arg == "--" {
      return None;
    }
    if !arg.starts_with('-') {
      return Some(index);
    }
    index += 1 + usize::from(consumes_following_token(args, index));
  }
  None
}

pub fn rotate_global_flags_before_command(
  args: &[String],
  public_commands: &HashSet<&str>,
  removed_commands: &HashSet<&str>,
) -> Vec<String> {
  let mut rotated = args.to_vec();
  let Some(index) = command_position(args) else {
    return rotated;
  };
  let command = args[index].as_str();
  if index == 0
    || !(public_commands.contains(command) || removed_commands.contains(command))
    || args[..index]
      .iter()
      .any(|arg| PROMPT_RUN_FLAGS.contains(&arg.as_str()) || arg == "--version" || arg == "-v")
  {
    return rotated;
  }
  let end = (index + 1..args.len())
    .find(|&at| args[at] == "--")
    .unwrap_or(args.len());
  rotated[..end].rotate_left(index);
  rotated
}

pub fn extract_help_command_path(args: &[String], from: usize) -> Option<Vec<String>> {
  let mut path: Vec<String> = Vec::new();
  let mut index = from;
  while index < args.len() {
    let arg = args[index].as_str();
    if arg == "--" {
      return None;
    }
    if arg == "--help" || arg == "-h" {
      return if path.is_empty() { None } else { Some(path) };
    }
    if arg.starts_with('-') {
      index += 1 + usize::from(consumes_following_token(args, index));
      continue;
    }
    path.push(arg.to_string());
    index += 1;
  }
  Some(path)
}

#[cfg(test)]
#[path = "global_flags_tests.rs"]
mod tests;
