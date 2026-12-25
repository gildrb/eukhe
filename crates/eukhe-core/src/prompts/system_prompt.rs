use std::borrow::Cow;
use std::path::PathBuf;

use eukhe_types::daemon::agent_tree::{TreePlace, TreeRole};

use crate::skills::{format_skills_for_prompt, Skill};

use super::layers;

/// The bundled skill the refinement trigger guidance keys on.
pub const REFINE_SKILL_NAME: &str = "refine";

/// Whether a prompt segment belongs to the cache-stable prefix or the
/// session-specific tail.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SegmentKind {
  /// Cacheable static prefix content (layer files, or a user replacement).
  Static,
  /// Session-specific tail content; must never leak into [`SegmentKind::Static`].
  Dynamic,
}

/// One named slice of the assembled prompt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PromptSegment {
  /// Stable segment name (`core`, `usage`, `packages`, `environment`, ...).
  pub name: &'static str,
  pub kind: SegmentKind,
  /// Provenance: the layer file, or what generated the segment. A user
  /// prompt names its flag or its file path.
  pub source: Cow<'static, str>,
  pub text: String,
}

impl PromptSegment {
  fn static_segment(
    name: &'static str,
    source: impl Into<Cow<'static, str>>,
    text: String,
  ) -> Self {
    Self {
      name,
      kind: SegmentKind::Static,
      source: source.into(),
      text,
    }
  }

  fn dynamic_segment(
    name: &'static str,
    source: impl Into<Cow<'static, str>>,
    text: String,
  ) -> Self {
    Self {
      name,
      kind: SegmentKind::Dynamic,
      source: source.into(),
      text,
    }
  }
}

/// The origin of system prompt text that the user gave.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PromptOrigin {
  /// Text in this flag (`--system-prompt` or `--append-system-prompt`).
  Flag(&'static str),
  /// Text from this file. The file is the argument of
  /// `--system-prompt-file` or `--append-system-prompt-file`, or a
  /// discovered `SYSTEM.md` or `APPEND_SYSTEM.md`.
  File(PathBuf),
}

impl std::fmt::Display for PromptOrigin {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    match self {
      PromptOrigin::Flag(flag) => f.write_str(flag),
      PromptOrigin::File(path) => write!(f, "{}", path.display()),
    }
  }
}

/// System prompt text that the user gave, with its origin.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourcedPrompt {
  pub origin: PromptOrigin,
  pub text: String,
}

/// The assembled prompt plus its per-layer breakdown. `cached_prefix_len` is
/// the byte length of the static prefix: `assembled[..cached_prefix_len]` is
/// byte-identical across every session that shares the same custom-prompt
/// and model-selection inputs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SystemPromptBreakdown {
  pub segments: Vec<PromptSegment>,
  pub assembled: String,
  pub cached_prefix_len: usize,
}

/// Inputs for one session's prompt. Static inputs (`custom_prompt`,
/// `model_prompt_extras`, `memory`) select the cached prefix; everything
/// else feeds the dynamic tail.
#[derive(Debug, Default)]
pub struct BuildSystemPromptOptions<'a> {
  /// Replaces the layered static prefix with user text. The dynamic tail
  /// still applies. The `custom` segment names its origin.
  pub custom_prompt: Option<SourcedPrompt>,
  /// The per-model additions resolved for the session's model
  /// (`model_prompts::load_model_prompts`); the last cached segment.
  pub model_prompt_extras: Option<&'a str>,
  /// Whether the resolved model accepts image input, when known.
  pub vision_capable: Option<bool>,
  /// Active tools. Tool schemas carry tool descriptions outside the prompt.
  pub selected_tools: Option<Vec<&'a str>>,
  /// Additional guideline bullets appended to the dynamic tail.
  pub prompt_guidelines: Option<Vec<String>>,
  /// Texts appended to the end of the prompt, in order. The
  /// `appended-prompt` segment names their origins.
  pub append_system_prompt: Vec<SourcedPrompt>,
  /// Working directory.
  pub cwd: String,
  /// Pre-loaded context files (path, content).
  pub context_files: Vec<(String, String)>,
  /// Pre-loaded skills.
  pub skills: Vec<Skill>,
  /// Whether to include the subagent surface in this session.
  pub allow_recursion: Option<bool>,
  /// Fixed recursive-agent depth for this session.
  pub rlm_depth: Option<u32>,
  /// Human-readable parent name or id for child communication doctrine.
  pub rlm_parent_agent: Option<&'a str>,
  /// The session's place in the agent tree: the prompt states its scope
  /// and whether it may split, so each node splits by the split rule of
  /// its own prompt, never by text its parent relays.
  pub tree: Option<&'a TreePlace>,
  /// Whether the session has no RLM child runtime (no daemon to spawn through).
  pub daemonless: bool,
  /// Enabled user-configured generic MCP servers.
  pub generic_mcp_servers: Vec<String>,
  /// The session's side of the chat memory: adds its static layer (how
  /// to read and navigate the view) and keeps volatile dates out of the
  /// prompt. A static input like `model_prompt_extras`, never derived
  /// from the depth.
  pub memory: Option<crate::memory::MemoryRole>,
  /// The session's part in the `main-worker` shape: main's and the
  /// worker's memory layers carry their doctrine.
  pub shape_role: ShapeRole,
}

/// A session's part in the `main-worker` shape.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ShapeRole {
  /// Not part of it: a `single` session, or any other child.
  #[default]
  Alone,
  /// Main: talks with the user and routes each message by tool.
  Main,
  /// Main's worker: does the work.
  Worker,
}

/// Build the system prompt (assembled text only).
#[must_use]
pub fn build_system_prompt(options: &BuildSystemPromptOptions) -> String {
  system_prompt_breakdown(options).assembled
}

/// Build the system prompt with its per-layer breakdown.
pub fn system_prompt_breakdown(options: &BuildSystemPromptOptions) -> SystemPromptBreakdown {
  let mut segments: Vec<PromptSegment> = Vec::new();
  let harness_memory = if let Some(role) = options.memory {
    segments.push(PromptSegment::static_segment(
      "memory",
      "chat memory (OptChat)",
      match (role, options.shape_role) {
        (crate::memory::MemoryRole::Root, ShapeRole::Main) => crate::memory::main_system_layer(),
        (crate::memory::MemoryRole::Root, ShapeRole::Alone) => crate::memory::memory_system_layer(),
        (crate::memory::MemoryRole::Root, ShapeRole::Worker) => {
          crate::memory::worker_system_layer()
        }
        (crate::memory::MemoryRole::Subagent, _) => crate::memory::subagent_system_layer(),
      },
    ));
    crate::refinement::HarnessMemory::Chat
  } else {
    crate::refinement::HarnessMemory::Harness
  };
  // The static prefix: the user's replacement prompt, or the layered
  // files rendered for the session's memory.
  if let Some(custom) = replacement_prompt(options.custom_prompt.as_ref()) {
    segments.push(PromptSegment::static_segment(
      "custom",
      custom.origin.to_string(),
      custom.text.clone(),
    ));
  } else {
    for (layer, text) in layers::rendered_prefix(harness_memory) {
      segments.push(PromptSegment::static_segment(
        layer.name,
        layer.source,
        text,
      ));
    }
    if let Some(extras) = options.model_prompt_extras {
      segments.push(PromptSegment::static_segment(
        layers::MODEL_PROMPTS.name,
        layers::MODEL_PROMPTS.source,
        extras.to_string(),
      ));
    }
  }
  let cached_prefix_len = segments
    .iter()
    .map(|segment| segment.text.len())
    .sum::<usize>()
    + 2 * segments.len().saturating_sub(1);

  let tools: &[&str] = options.selected_tools.as_deref().unwrap_or(&["python"]);
  let has_python = tools.contains(&"python");
  let has_file_access = has_python || tools.contains(&"bash");

  if has_python {
    segments.push(PromptSegment::dynamic_segment(
      "packages",
      "kernel bootstrap defaults",
      packages_section(),
    ));
  }

  if has_file_access {
    let inventory = format_skills_for_prompt(&options.skills);
    if !inventory.is_empty() {
      segments.push(PromptSegment::dynamic_segment(
        "skills-inventory",
        "skill discovery",
        inventory,
      ));
    }
  }

  if has_python && !options.generic_mcp_servers.is_empty() {
    segments.push(PromptSegment::dynamic_segment(
      "mcp-servers",
      "generic MCP settings",
      format_generic_mcp_guidance(&options.generic_mcp_servers),
    ));
  }

  segments.push(PromptSegment::dynamic_segment(
    "session-role",
    "RLM recursion state",
    session_role_section(options, has_python),
  ));

  let guidelines = options
    .prompt_guidelines
    .as_deref()
    .map_or_default(format_prompt_guidelines);
  if !guidelines.is_empty() {
    segments.push(PromptSegment::dynamic_segment(
      "additional-guidance",
      "prompt guidelines",
      format!("# Additional Guidance\n\n{guidelines}"),
    ));
  }

  let appended: Vec<&SourcedPrompt> = options
    .append_system_prompt
    .iter()
    .filter(|extra| !extra.text.is_empty())
    .collect();
  if !appended.is_empty() {
    segments.push(PromptSegment::dynamic_segment(
      "appended-prompt",
      appended
        .iter()
        .map(|extra| extra.origin.to_string())
        .collect::<Vec<_>>()
        .join(", "),
      appended
        .iter()
        .map(|extra| extra.text.as_ref())
        .collect::<Vec<_>>()
        .join("\n\n"),
    ));
  }
  if let Some(critical) = closing_block(options.custom_prompt.as_ref()) {
    segments.push(PromptSegment::dynamic_segment(
      CLOSING_SEGMENT,
      layers::CRITICAL.source,
      critical.to_string(),
    ));
  }
  if !options.context_files.is_empty() {
    segments.push(PromptSegment::dynamic_segment(
      "project-context",
      "AGENTS.md discovery",
      context_files_section(&options.context_files),
    ));
  }
  segments.push(PromptSegment::dynamic_segment(
    "environment",
    "session configuration",
    environment_section(options, has_python),
  ));

  let assembled = segments
    .iter()
    .map(|segment| segment.text.as_ref())
    .collect::<Vec<_>>()
    .join("\n\n");
  SystemPromptBreakdown {
    segments,
    assembled,
    cached_prefix_len,
  }
}

/// The name of the segment the closing `<critical>` block forms.
pub const CLOSING_SEGMENT: &str = layers::CRITICAL.name;

fn replacement_prompt(custom: Option<&SourcedPrompt>) -> Option<&SourcedPrompt> {
  custom.filter(|prompt| !prompt.text.is_empty())
}

/// The `<critical>` block (`layers/critical.md`) that closes the
/// install-stable part of the prompt, absent when the user's prompt
/// replaces the layered defaults. Only the project's instructions and the
/// environment follow it.
#[must_use]
pub fn closing_block(custom_prompt: Option<&SourcedPrompt>) -> Option<&'static str> {
  replacement_prompt(custom_prompt)
    .is_none()
    .then(|| layers::CRITICAL_LAYER.trim())
}

/// The kernel's packages, within the prompt budget (`budget_tests`): the
/// import names of Eukhe's lock and the command that locks any other.
fn packages_section() -> String {
  let [rest @ .., (_, last)] = crate::kernel::LOCKED_PACKAGES;
  let rest: Vec<&str> = rest.iter().map(|(_, import)| *import).collect();
  format!(
        "Python packages: importing {} or {last} installs its locked version. For any other, run `eukhe kernel lock <pkg>` in bash first.",
        rest.join(", ")
    )
}

fn context_files_section(context_files: &[(String, String)]) -> String {
  let mut lines = vec![
    "# Project Context".to_string(),
    String::new(),
    "Project-specific instructions and guidelines:".to_string(),
    String::new(),
  ];
  for (file_path, content) in context_files {
    lines.push(format!("## {file_path}\n\n{content}"));
  }
  lines.join("\n")
}

fn environment_section(options: &BuildSystemPromptOptions, has_python: bool) -> String {
  let cwd = options.cwd.replace('\\', "/");
  // A chat-memory session keeps volatile content out of the cached prompt
  // (the date changes daily); `date(id)` gives the time of any message.
  let mut lines = Vec::new();
  if options.memory.is_none() {
    lines.push(format!("Current date: {}", today()));
  }
  lines.push(format!("Working directory: {cwd}"));
  if options.vision_capable == Some(true) {
    lines.push(format!(
      "Images: `read` shows a PNG or JPEG{}. \
       An image stays in context for the rest of the session: measure layout in code, and look at one screenshot per check, clipped to the part it checks.",
      if has_python {
        "; `await attach_image.run(path)` in `python` resizes a larger one"
      } else {
        ""
      }
    ));
  } else if options.vision_capable == Some(false) {
    lines.push("This model cannot see images.".to_string());
  }
  lines.join("\n")
}

fn session_role_section(options: &BuildSystemPromptOptions, has_python: bool) -> String {
  let depth = options.rlm_depth.unwrap_or(0);
  let mut lines = vec![format!(
    "Recursive agent depth: {depth}{}",
    if depth == 0 { " (root)" } else { " (not root)" }
  )];
  if options.daemonless {
    lines.push(
            "Subagents are unavailable in this session (no child runtime): rlm.split and rlm.spawn will error. Plan to do all work yourself."
                .to_string(),
        );
  }
  if !has_python {
    lines.push(
            "This session has no Python REPL (`python` tool): the programmatic tools described above are unavailable here."
                .to_string(),
        );
  }
  if options.allow_recursion == Some(false) {
    lines.push("Subagent spawning is disabled in this session.".to_string());
  }
  if let Some(place) = options
    .tree
    .filter(|_| !options.daemonless && options.allow_recursion != Some(false))
  {
    lines.push(tree_line(place));
  }
  if depth > 0 {
    lines.push(format!(
      "You are a child agent spawned by {}. Task prompts are labeled `[task from parent]`.",
      options.rlm_parent_agent.unwrap_or("your parent agent")
    ));
    if has_python {
      lines.push(
                "When a task calls for an answer, send it with `await agent_message.send(message, receiver_role=\"parent\")`: that message is your hand-back; not every message or task needs a reply. Keep going until the task is closed, every acceptance criterion met; if truly blocked, the reply names what you tried and the exact blocker. A plan, a promise of further work, or a question tools can answer never ends your turn.".to_string(),
            );
      lines.push(
                "For long-running work, report brief progress with `await rlm.progress_note('...')` (at most 512 characters, throttled to about one note per 10 seconds); the parent sees notes without needing a reply.".to_string(),
            );
    }
  }
  lines.join("\n")
}

/// The session's node of the agent tree and its write scope.
fn tree_line(place: &TreePlace) -> String {
  // A split child and a workflow's node work in their own copy, a git
  // repository whose one commit is the copy at their start.
  let (node, copy) = match place.role {
    TreeRole::Help => {
      return "Agent tree: you are a read-only help agent: never write files. Use `workflow` to delegate further read-only work; keep every delegated write scope empty. A read-only help agent has no shell (no network, no tests); an agent that needs a shell must be given a small write scope, such as a report file.".to_string()
    }
    TreeRole::Root => ("the root".to_string(), ""),
    TreeRole::Left | TreeRole::Right | TreeRole::Integrator => (
      format!("node {}", place.path),
      " Your workspace is your own copy: `git status` and `git diff` show your changes \
             since your start.",
    ),
  };
  let scope = if place.scope.iter().any(String::is_empty) {
    "whole workspace".to_string()
  } else {
    let paths: Vec<String> = place.scope.iter().map(|path| format!("`{path}`")).collect();
    format!("{}; write only there", paths.join(", "))
  };
  let room = "You may split into two children with disjoint non-empty write scopes.";
  format!("Agent tree: you are {node} ({scope}). {room}{copy}")
}

pub(crate) fn today() -> String {
  // UTC date in YYYY-MM-DD form; the prompt is date context only.
  let days = std::time::SystemTime::now()
    .duration_since(std::time::UNIX_EPOCH)
    .map_or(0, |duration| duration.as_secs() / 86_400);
  let (year, month, day) = eukhe_types::calendar::civil_from_days(days as i64);
  format!("{year:04}-{month:02}-{day:02}")
}

fn format_prompt_guidelines(guidelines: &[String]) -> String {
  let mut seen = std::collections::HashSet::new();
  let mut list = Vec::new();
  for guideline in guidelines {
    let normalized = guideline.trim();
    if !normalized.is_empty() && seen.insert(normalized) {
      list.push(format!("- {normalized}"));
    }
  }
  list.join("\n")
}

fn format_generic_mcp_guidance(servers: &[String]) -> String {
  let enabled: std::collections::BTreeSet<_> = servers.iter().collect();
  let mut lines = vec![
        "# Generic MCP Connections".to_string(),
        String::new(),
        "Generic MCP connections are accessed through the pre-imported Python `mcp` object in the Python REPL, not as top-level native tool namespaces or installed Python skills.".to_string(),
        format!(
            "Enabled generic MCP servers: {}.",
            enabled
                .iter()
                .map(|server| format!("`{server}`"))
                .collect::<Vec<_>>()
                .join(", ")
        ),
    ];
  lines.push(
    "For each server, use `await mcp.list_tools(\"<server>\")`, then `await mcp.call_tool(\"<server>\", \"<tool>\", arguments)`."
      .to_string(),
  );
  lines.join("\n")
}

#[cfg(test)]
#[path = "system_prompt_tests.rs"]
mod tests;
