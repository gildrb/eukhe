//! Leading global-flag scanning, ported from `cli/global-flags.ts`. Both the
//! public command router and the arg parser must agree on which token is the
//! subcommand, so flag consumption mirrors `parse_args` exactly.

use std::collections::HashSet;

/// Global flags that consume the next argument as their value.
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

/// A required option value may be free-form text, a prompt with YAML
/// frontmatter, or an ordinary word. A bare separator is never a value.
pub(crate) fn accepts_value(flag: &str, value: &str) -> bool {
    value != "--"
        && match flag {
            "--system-prompt" | "--append-system-prompt" => true,
            "--goal" | "--autonomous-gate" | "--accept-cmd" | "--accept-judge"
            | "--accept-evidence" => !value.starts_with("--"),
            _ => !value.starts_with('-'),
        }
}

pub(crate) fn is_selector(word: &str) -> bool {
    !word.starts_with(['-', '@'])
}

pub(crate) fn is_print_message(word: &str) -> bool {
    is_selector(word) || word.starts_with("---")
}

/// Flags that mark a one-shot prompt run; their positional is a message.
pub const PROMPT_RUN_FLAGS: [&str; 6] = [
    "--print",
    "-p",
    "--system-prompt",
    "--append-system-prompt",
    "--system-prompt-file",
    "--append-system-prompt-file",
];

/// parseArgs-known long flags that take no separate value.
const GLOBAL_BOOLEAN_FLAGS: [&str; 13] = [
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
    "--rex",
];

/// True when parseArgs consumes the token after `args[index]` as part of the
/// flag at `args[index]`, mirroring `consumesFollowingToken` in global-flags.ts.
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

/// Only an unescaped first positional can name a command. An option's
/// value is never a candidate, even if it spells a command name.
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

/// Move leading global flags behind the subcommand they were written in front
/// of, mirroring `rotateGlobalFlagsBeforeCommand`. Arguments are returned
/// unchanged when no known command is present, when `--` already escaped the
/// token, and for one-shot prompt runs.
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
        || args[..index].iter().any(|arg| {
            PROMPT_RUN_FLAGS.contains(&arg.as_str()) || arg == "--version" || arg == "-v"
        })
    {
        return rotated;
    }
    let end = (index + 1..args.len())
        .find(|&at| args[at] == "--")
        .unwrap_or(args.len());
    rotated[..end].rotate_left(index);
    rotated
}

/// The command path a `help` request names, with global run flags (and their
/// values) excluded, mirroring `extractHelpCommandPath`. Returns `None` when
/// the tail contains `--` or a bare explicit `--help`/`-h`.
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
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(std::string::ToString::to_string).collect()
    }

    fn sets() -> (HashSet<&'static str>, HashSet<&'static str>) {
        let mut public = HashSet::new();
        public.insert("status");
        let mut removed = HashSet::new();
        removed.insert("daemon");
        (public, removed)
    }

    #[test]
    fn rotates_flags_before_command() {
        let (public, removed) = sets();
        let rotated =
            rotate_global_flags_before_command(&args(&["--offline", "status"]), &public, &removed);
        assert_eq!(rotated, args(&["status", "--offline"]));
    }

    #[test]
    fn keeps_flags_for_prompt_runs() {
        let (public, removed) = sets();
        let rotated =
            rotate_global_flags_before_command(&args(&["-p", "status"]), &public, &removed);
        assert_eq!(rotated, args(&["-p", "status"]));
    }

    #[test]
    fn keeps_version_ahead_of_routing() {
        let (public, removed) = sets();
        let rotated =
            rotate_global_flags_before_command(&args(&["--version", "status"]), &public, &removed);
        assert_eq!(rotated, args(&["--version", "status"]));
    }

    #[test]
    fn skips_consumed_flag_values() {
        let (public, removed) = sets();
        let rotated = rotate_global_flags_before_command(
            &args(&["--provider", "status", "status"]),
            &public,
            &removed,
        );
        assert_eq!(rotated, args(&["status", "--provider", "status"]));
    }

    #[test]
    fn extracts_help_path_skipping_flag_values() {
        let path = extract_help_command_path(&args(&["--offline", "status"]), 1);
        assert_eq!(path, Some(args(&["status"])));
        // `help --resume status` asks about nothing: status is the resume selector.
        let path = extract_help_command_path(&args(&["help", "--resume", "status"]), 1);
        assert_eq!(path, Some(Vec::<String>::new()));
        let path = extract_help_command_path(&args(&["help", "--offline", "status"]), 1);
        assert_eq!(path, Some(args(&["status"])));
        let path = extract_help_command_path(&args(&["help", "--", "status"]), 1);
        assert_eq!(path, None);
    }
}
