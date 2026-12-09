//! `eukhe prompt`: dump the fully-assembled effective system prompt
//! with its per-layer breakdown. Assembles the prompt exactly the way a
//! fresh root session would (same resource loading, MCP gating, and tool
//! surface), without starting a session or a provider.

use eukhe_core::resources::{load_resources, ResourceLoaderOptions};
use eukhe_core::settings::SettingsManager;

use crate::config::get_agent_dir;

/// The command's parsed arguments.
#[derive(Debug, Default, PartialEq, Eq)]
struct PromptCommandArgs {
    model: Option<String>,
    cwd: Option<String>,
    json: bool,
}

/// What the `prompt` arguments ask for.
#[derive(Debug, PartialEq, Eq)]
enum PromptRequest {
    /// `--help` / `-h`: the usage (the help surface prints it).
    Help,
    Run(PromptCommandArgs),
}

/// Why the `prompt` arguments do not parse.
#[derive(Debug, PartialEq, Eq, thiserror::Error)]
enum PromptUsageError {
    #[error("{0} requires a value")]
    MissingValue(&'static str),
    #[error("unknown option: {0}")]
    UnknownOption(String),
}

fn parse_args(args: &[String]) -> Result<PromptRequest, PromptUsageError> {
    let mut parsed = PromptCommandArgs::default();
    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        match arg.as_str() {
            "--json" => parsed.json = true,
            "--model" => {
                let value = rest
                    .next()
                    .ok_or(PromptUsageError::MissingValue("--model"))?;
                parsed.model = Some(value.clone());
            }
            "--cwd" => {
                let value = rest.next().ok_or(PromptUsageError::MissingValue("--cwd"))?;
                parsed.cwd = Some(value.clone());
            }
            "--help" | "-h" => return Ok(PromptRequest::Help),
            other => return Err(PromptUsageError::UnknownOption(other.to_owned())),
        }
    }
    Ok(PromptRequest::Run(parsed))
}

/// Run the `prompt` command; returns the process exit code.
pub fn run_prompt_command(args: &[String]) -> i32 {
    let parsed = match parse_args(args) {
        Ok(PromptRequest::Run(parsed)) => parsed,
        Ok(PromptRequest::Help) => {
            match crate::command_registry::format_command_help(&["prompt"]) {
                Some(help) => println!("{help}"),
                None => eprintln!("Error: the prompt help entry is missing from the registry"),
            }
            return 0;
        }
        Err(error) => {
            eprintln!("Error: {error}");
            eprintln!("Run \"eukhe help prompt\" for usage.");
            return 2;
        }
    };
    let cwd = parsed
        .cwd
        .map(std::path::PathBuf::from)
        .or_else(|| std::env::current_dir().ok())
        .unwrap_or_else(|| std::path::PathBuf::from("."));
    match assemble_breakdown(&cwd, parsed.model.as_deref()) {
        Ok((breakdown, errors)) => {
            for error in &errors {
                eprintln!("Error: {error}");
            }
            if parsed.json {
                return print_json(&breakdown);
            }
            print_text(&breakdown);
            0
        }
        Err(error) => {
            eprintln!("Error: {error:#}");
            1
        }
    }
}

fn assemble_breakdown(
    cwd: &std::path::Path,
    model: Option<&str>,
) -> anyhow::Result<(eukhe_core::prompts::SystemPromptBreakdown, Vec<String>)> {
    let agent_dir = get_agent_dir();
    let model_prompts = eukhe_core::prompts::model_prompts::load_model_prompts(model, &agent_dir);
    let settings = SettingsManager::create(cwd, &agent_dir);
    // MCP gating: auth-gated built-in integrations drop their skills;
    // enabled persistent generic servers add the prompt MCP guidance.
    let (user_servers, mcp_diagnostics) =
        eukhe_core::mcp::parse_user_servers(&settings.get_mcp_servers());
    let (skill_overrides, generic_servers, _manager) =
        eukhe_core::mcp::McpManager::prompt_gating(user_servers, &agent_dir);
    let resources = load_resources(ResourceLoaderOptions {
        extra_builtin_skill_overrides: skill_overrides,
        system_prompt: None,
        ..ResourceLoaderOptions::new(cwd.to_path_buf(), agent_dir)
    })?;
    let root = eukhe_core::durable::children::root_place();
    let breakdown = eukhe_core::prompts::system_prompt::system_prompt_breakdown(
        &eukhe_core::prompts::BuildSystemPromptOptions {
            cwd: cwd.display().to_string(),
            model_prompt_extras: model_prompts.extras.as_deref(),
            custom_prompt: resources.system_prompt.clone(),
            append_system_prompt: resources.append_system_prompt.clone(),
            context_files: resources
                .agents_files
                .iter()
                .map(|file| (file.path.display().to_string(), file.content.clone()))
                .collect(),
            skills: resources.skills.clone(),
            // The shipped model-tool surface: `python` plus the chat
            // memory's `zoom`/`date`; bash/edit are kernel-resident
            // programmatic tools.
            selected_tools: Some(vec!["python", "zoom", "date"]),
            allow_recursion: Some(true),
            generic_mcp_servers: generic_servers,
            rlm_depth: Some(0),
            // A fresh root session is the agent tree's root.
            tree: Some(&root),
            // A fresh root session reads the chat memory's view.
            memory: Some(eukhe_core::memory::MemoryRole::Root),
            ..Default::default()
        },
    );
    let mut errors = model_prompts.errors;
    errors.extend(mcp_diagnostics.iter().map(ToString::to_string));
    Ok((breakdown, errors))
}

fn print_text(breakdown: &eukhe_core::prompts::SystemPromptBreakdown) {
    println!("# eukhe system prompt breakdown");
    println!();
    println!("cached prefix (static layers, byte-stable across sessions):");
    for segment in &breakdown.segments {
        if segment.kind == eukhe_core::prompts::SegmentKind::Static {
            print_segment(segment);
        }
    }
    println!("dynamic tail (install-, then project-specific, after the cached prefix):");
    for segment in &breakdown.segments {
        if segment.kind == eukhe_core::prompts::SegmentKind::Dynamic {
            print_segment(segment);
        }
    }
    println!();
    println!(
        "cached prefix: {} of {} total chars; dynamic tail follows",
        breakdown.cached_prefix_len,
        breakdown.assembled.len()
    );
    println!();
    println!("{}", breakdown.assembled);
}

fn print_segment(segment: &eukhe_core::prompts::PromptSegment) {
    println!(
        "  {:<20} {:<38} {:>7} chars",
        segment.name,
        segment.source,
        segment.text.chars().count()
    );
}

/// Print the document through the JSON contract; `1` when it cannot
/// serialize (a contract bug, reported on stderr).
fn print_json(breakdown: &eukhe_core::prompts::SystemPromptBreakdown) -> i32 {
    let segments = breakdown
        .segments
        .iter()
        .map(|segment| {
            serde_json::json!({
                "name": segment.name,
                "kind": if segment.kind == eukhe_core::prompts::SegmentKind::Static { "static" } else { "dynamic" },
                "source": segment.source,
                "chars": segment.text.chars().count(),
            })
        })
        .collect::<Vec<_>>();
    match crate::json_out::print_json_document(&serde_json::json!({
        "segments": segments,
        "cachedPrefixLen": breakdown.cached_prefix_len,
        "prompt": breakdown.assembled,
    })) {
        Ok(()) => 0,
        Err(error) => {
            eprintln!("Error: {error}");
            1
        }
    }
}

#[cfg(test)]
mod tests {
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
            Err(PromptUsageError::UnknownOption("--bogus".to_string()))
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
        let dir = tempfile::tempdir().unwrap();
        let (breakdown, errors) = assemble_breakdown(dir.path(), Some("mock/mock-1")).unwrap();
        assert_eq!(errors, [] as [std::string::String; 0]);
        // The chat memory layer leads (`OptChat` sec. 7.2), then the harness.
        assert!(breakdown
            .assembled
            .starts_with(&eukhe_core::memory::memory_system_layer()));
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
                segment.kind == eukhe_core::prompts::SegmentKind::Static,
                "segment {} on the wrong side of the cache boundary",
                segment.name
            );
        }
    }
}
