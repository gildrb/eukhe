use eukhe_core::resources::settings::SettingsManager;
use eukhe_core::resources::{load_resources, ResourceLoaderOptions};

use crate::config::get_agent_dir;
use crate::public_command::ArgumentError;

#[derive(Debug, Default, PartialEq, Eq)]
struct PromptCommandArgs {
  model: Option<String>,
  cwd: Option<String>,
  json: bool,
}

#[derive(Debug, PartialEq, Eq)]
enum PromptRequest {
  Help,
  Run(PromptCommandArgs),
}

fn parse_args(args: &[String]) -> Result<PromptRequest, ArgumentError> {
  let mut parsed = PromptCommandArgs::default();
  let mut rest = args.iter();
  while let Some(arg) = rest.next() {
    match arg.as_str() {
      "--json" => parsed.json = true,
      "--model" => {
        let Some(value) = rest.next() else {
          return Err(::core::convert::Into::into(ArgumentError::MissingValue(
            "--model".to_owned(),
          )));
        };
        parsed.model = Some(value.clone());
      }
      "--cwd" => {
        let Some(value) = rest.next() else {
          return Err(::core::convert::Into::into(ArgumentError::MissingValue(
            "--cwd".to_owned(),
          )));
        };
        parsed.cwd = Some(value.clone());
      }
      "--help" | "-h" => return Ok(PromptRequest::Help),
      other => return Err(ArgumentError::UnknownOption(other.to_owned())),
    }
  }
  Ok(PromptRequest::Run(parsed))
}

pub fn run_prompt_command(args: &[String]) -> i32 {
  let parsed = match parse_args(args) {
    Ok(PromptRequest::Run(parsed)) => parsed,
    Ok(PromptRequest::Help) => {
      if let Some(help) = crate::command_registry::format_command_help(&["prompt"]) {
        println!("{help}");
      } else {
        eprintln!("Error: the prompt help entry is missing from the registry");
      }
      return 0;
    }
    Err(error) => return crate::public_command::usage_failure("prompt", error),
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
        return print_json(&breakdown, &errors);
      }
      print_text(&breakdown);
      0
    }
    Err(error) => crate::public_command::fail(error),
  }
}

fn assemble_breakdown(
  cwd: &std::path::Path,
  model: Option<&str>,
) -> anyhow::Result<(
  eukhe_core::session::prompts::SystemPromptBreakdown,
  Vec<String>,
)> {
  let agent_dir = get_agent_dir();
  let model_prompts =
    eukhe_core::session::prompts::model_prompts::load_model_prompts(model, &agent_dir);
  let settings = SettingsManager::create(cwd, &agent_dir);
  let (user_servers, mcp_diagnostics) =
    eukhe_core::providers::mcp::parse_user_servers(&settings.get_mcp_servers());
  let (skill_overrides, generic_servers, _manager) =
    eukhe_core::providers::mcp::McpManager::prompt_gating(user_servers, &agent_dir);
  let resources = load_resources(ResourceLoaderOptions {
    extra_builtin_skill_overrides: skill_overrides,
    system_prompt: None,
    ..ResourceLoaderOptions::new(cwd.to_path_buf(), agent_dir)
  })?;
  let root = eukhe_core::orchestration::children::root_place();
  let root_tools = eukhe_core::session::root_prompt_tools();
  let selected_tools: Vec<&str> = root_tools.iter().map(String::as_str).collect();
  let breakdown = eukhe_core::session::prompts::system_prompt::system_prompt_breakdown(
    &eukhe_core::session::prompts::BuildSystemPromptOptions {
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
      selected_tools: Some(selected_tools),
      allow_recursion: Some(true),
      generic_mcp_servers: generic_servers,
      rlm_depth: Some(0),
      tree: Some(&root),
      memory: Some(eukhe_core::session::memory::MemoryRole::Root),
      ..Default::default()
    },
  );
  let mut errors = model_prompts.errors;
  errors.extend(mcp_diagnostics.iter().map(ToString::to_string));
  errors.extend(resources.skill_diagnostics.iter().map(ToString::to_string));
  errors.extend(resources.prompt_diagnostics.iter().map(ToString::to_string));
  Ok((breakdown, errors))
}

fn print_text(breakdown: &eukhe_core::session::prompts::SystemPromptBreakdown) {
  println!("# eukhe system prompt breakdown");
  println!();
  println!("cached prefix (static layers, byte-stable across sessions):");
  let (cached, tail): (Vec<_>, Vec<_>) = breakdown
    .segments
    .iter()
    .partition(|segment| segment.kind == eukhe_core::session::prompts::SegmentKind::Static);
  for segment in cached {
    print_segment(segment);
  }
  println!("dynamic tail (install-, then project-specific, after the cached prefix):");
  for segment in tail {
    print_segment(segment);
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

fn print_segment(segment: &eukhe_core::session::prompts::PromptSegment) {
  println!(
    "  {:<20} {:<38} {:>7} chars",
    segment.name,
    segment.source,
    segment.text.chars().count()
  );
}

fn print_json(
  breakdown: &eukhe_core::session::prompts::SystemPromptBreakdown,
  diagnostics: &[String],
) -> i32 {
  let segments = breakdown
        .segments
        .iter()
        .map(|segment| {
            serde_json::json!({
                "name": segment.name,
                "kind": if segment.kind == eukhe_core::session::prompts::SegmentKind::Static { "static" } else { "dynamic" },
                "source": segment.source,
                "chars": segment.text.chars().count(),
            })
        })
        .collect::<Vec<_>>();
  crate::json_out::print_result(&serde_json::json!({
      "segments": segments,
      "cachedPrefixLen": breakdown.cached_prefix_len,
      "prompt": breakdown.assembled,
      "diagnostics": diagnostics,
  }))
}

#[cfg(test)]
#[path = "prompt_command_tests.rs"]
mod tests;
