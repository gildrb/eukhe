//! The builtin slash-command vocabulary. Port of `core/slash-commands.ts`:
//! the command table every surface shares (the interactive TUI, the session
//! engine's command admission, and CLI suggestion help), plus the parse
//! over it. The suggestion for a mistyped name is the compiled core's
//! (`eukhe_bend::rules::slash`).
//!
//! Pure data and pure functions only. This is the shared-vocabulary crate:
//! the TUI cannot import the session engine, and one table must serve both
//! sides, so the data lives here (the TS product keeps the same single
//! table in core and imports it from its TUI).

use std::collections::HashMap;

use crate::model_roles::ModelRole;

/// Session-executed commands (their behavior lives in the session engine).
pub const SESSION_SLASH_COMMAND_NAMES: [&str; 10] = [
    "compact",
    "refine",
    "rules",
    "auto",
    "accept",
    "remind",
    "force",
    "dynamic-workflow",
    "autoresearch",
    "loop",
];

/// Durable row custom types (TS core/messages.ts): the command echo and its
/// result, as persisted in sessions and rendered by every surface.
pub const SESSION_SLASH_COMMAND_CUSTOM_TYPE: &str = "session_slash_command";
pub const SESSION_SLASH_COMMAND_RESULT_CUSTOM_TYPE: &str = "session_slash_command_result";

/// True when `value` names a session-executed command.
#[must_use]
pub fn is_session_slash_command_name(value: &str) -> bool {
    SESSION_SLASH_COMMAND_NAMES.contains(&value)
}

/// Where a command executes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SlashCommandExecution {
    /// Client-side UI action (default).
    Client,
    /// Session-engine behavior.
    Session,
}

/// One builtin slash command. Descriptions and argument hints are
/// user-facing: keep them byte-identical to the TS table. `update` is the
/// one sanctioned divergence (the 2026-09-27 operator directive): it is
/// the TS->Rust migration path, not the TS update surface.
#[derive(Debug, Clone, PartialEq)]
pub struct BuiltinSlashCommand {
    pub name: &'static str,
    pub description: &'static str,
    pub execution: SlashCommandExecution,
    pub argument_hint: Option<&'static str>,
    pub aliases: &'static [&'static str],
    pub takes_argument: bool,
    /// The words that may follow the name, each a path of its own
    /// (`/memory model`). The interface adds the lists that depend on the
    /// live session (`/tier`, `/effort`, `/workflows size`,
    /// `/dynamic-workflow --size`).
    pub subcommands: &'static [Subcommand],
    /// The bare command runs its default (`/memory` is `/memory view`)
    /// instead of waiting for a subcommand.
    pub subcommand_optional: bool,
}

/// One subcommand: the next word of a command's path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Subcommand {
    pub name: &'static str,
    pub description: &'static str,
    /// The text that follows it, shown as the ghost hint; `<..>` when it
    /// is required (Enter waits for it).
    pub usage: Option<&'static str>,
}

const MEMORY_SUBCOMMANDS: &[Subcommand] = &[
    Subcommand {
        name: "view",
        description: "Browse the chat memory as a dated, expandable tree",
        usage: None,
    },
    Subcommand {
        name: "model",
        description:
            "Select the model used for memory compaction (the /model hub at the memory role)",
        usage: None,
    },
];

/// The `/model` subcommand that sets the all-roles model (`modelRoles.all`).
pub const MODEL_ALL_ROLES_SUBCOMMAND: &str = "--all";

/// `/model <role>`: one subcommand per model role, in hub order, then
/// `/model --all [provider/model]` (the all-roles model, the hub's last
/// row).
const MODEL_SUBCOMMANDS: [Subcommand; ModelRole::ALL.len() + 1] = {
    let mut out = [Subcommand {
        name: "",
        description: "",
        usage: None,
    }; ModelRole::ALL.len() + 1];
    let mut i = 0;
    while i < ModelRole::ALL.len() {
        let role = ModelRole::ALL[i];
        out[i] = Subcommand {
            name: role.id(),
            description: role.label(),
            usage: None,
        };
        i += 1;
    }
    out[i] = Subcommand {
        name: MODEL_ALL_ROLES_SUBCOMMAND,
        description: "The model of every role without its own: switches the session to it and saves it (no model: opens the picker)",
        usage: Some("[provider/model]"),
    };
    out
};

/// `/models refresh`.
pub const MODELS_REFRESH_SUBCOMMAND: &str = "refresh";

const MODELS_SUBCOMMANDS: &[Subcommand] = &[Subcommand {
    name: MODELS_REFRESH_SUBCOMMAND,
    description: "Ask the signed-in providers for their model lists and add the new models",
    usage: None,
}];

const WORKFLOWS_SUBCOMMANDS: &[Subcommand] = &[Subcommand {
    name: "size",
    description: "Select the default dynamic workflow size (opens selector UI)",
    usage: Some("[small|medium|large]"),
}];

const DYNAMIC_WORKFLOW_SUBCOMMANDS: &[Subcommand] = &[Subcommand {
    name: "--size",
    description: "The size of this run",
    usage: Some("<small|medium|large> <request>"),
}];

const AUTORESEARCH_SUBCOMMANDS: &[Subcommand] = &[
    Subcommand {
        name: "status",
        description: "Show the autoresearch session of this branch",
        usage: None,
    },
    Subcommand {
        name: "off",
        description: "Turn autoresearch mode and its loop off",
        usage: None,
    },
    Subcommand {
        name: "clear",
        description: "Turn autoresearch off and close the session of this branch",
        usage: None,
    },
];

const EFFECTS_SUBCOMMANDS: &[Subcommand] = &[
    Subcommand {
        name: "ran",
        description: "Correct a step treated as not run: it ran",
        usage: Some("<id>"),
    },
    Subcommand {
        name: "not-run",
        description: "Confirm a step treated as not run did not run",
        usage: Some("<id>"),
    },
];

/// The rule command's usage in the terminal and phone help.
pub const RULES_HELP: &str =
    "/rules [--global] <complaint>  Save a rule for this project or, with --global, all projects";

const CANONICAL_BUILTIN_SLASH_COMMANDS: &[BuiltinSlashCommand] = &[
    BuiltinSlashCommand { name: "settings", description: "Open settings menu", execution: SlashCommandExecution::Client, argument_hint: None, aliases: &[], takes_argument: false, subcommands: &[], subcommand_optional: false },
    BuiltinSlashCommand { name: "model", description: "Set the model of each role (opens the model hub; /model <role> opens it at that role; /model --all <provider/model> sets the model of every role). Only /model switches the model: an agent asked in chat cannot; model.backups lists the models automatic failover may use", execution: SlashCommandExecution::Client, argument_hint: Some("[role|--all]"), aliases: &[], takes_argument: false, subcommands: &MODEL_SUBCOMMANDS, subcommand_optional: true },
    BuiltinSlashCommand { name: "scoped-models", description: "Choose the models Ctrl+P steps through", execution: SlashCommandExecution::Client, argument_hint: None, aliases: &["scoped"], takes_argument: false, subcommands: &[], subcommand_optional: false },
    BuiltinSlashCommand { name: "models", description: "Open the model hub; /models refresh adds the models the signed-in providers offer now", execution: SlashCommandExecution::Client, argument_hint: Some("[refresh]"), aliases: &[], takes_argument: false, subcommands: MODELS_SUBCOMMANDS, subcommand_optional: true },
    BuiltinSlashCommand { name: "memory", description: "Browse the chat memory as a dated, expandable tree", execution: SlashCommandExecution::Client, argument_hint: Some("[view|model]"), aliases: &[], takes_argument: false, subcommands: MEMORY_SUBCOMMANDS, subcommand_optional: true },
    BuiltinSlashCommand { name: "effort", description: "Select reasoning/thinking level (opens selector UI)", execution: SlashCommandExecution::Client, argument_hint: Some("[level]"), aliases: &["thinking"], takes_argument: false, subcommands: &[], subcommand_optional: true },
    BuiltinSlashCommand { name: "fast", description: "Toggle OpenAI Fast mode", execution: SlashCommandExecution::Client, argument_hint: None, aliases: &[], takes_argument: false, subcommands: &[], subcommand_optional: false },
    BuiltinSlashCommand { name: "tier", description: "Show or set the service tier", execution: SlashCommandExecution::Client, argument_hint: Some("[default|flex|priority|auto]"), aliases: &[], takes_argument: false, subcommands: &[], subcommand_optional: true },
    BuiltinSlashCommand { name: "export", description: "Export session (HTML default, or specify path: .html/.jsonl)", execution: SlashCommandExecution::Client, argument_hint: Some("[path]"), aliases: &[], takes_argument: true, subcommands: &[], subcommand_optional: false },
    BuiltinSlashCommand { name: "import", description: "Import and resume a session from a JSONL file", execution: SlashCommandExecution::Client, argument_hint: Some("<path.jsonl>"), aliases: &[], takes_argument: true, subcommands: &[], subcommand_optional: false },
    BuiltinSlashCommand { name: "copy", description: "Copy last agent message to clipboard", execution: SlashCommandExecution::Client, argument_hint: None, aliases: &[], takes_argument: false, subcommands: &[], subcommand_optional: false },
    BuiltinSlashCommand { name: "btw", description: "Ask a side question without adding it to the session; replies follow up, esc returns", execution: SlashCommandExecution::Client, argument_hint: Some("<question>"), aliases: &["side"], takes_argument: true, subcommands: &[], subcommand_optional: false },
    BuiltinSlashCommand { name: "name", description: "Set or show the session display name", execution: SlashCommandExecution::Client, argument_hint: Some("[name]"), aliases: &["rename"], takes_argument: true, subcommands: &[], subcommand_optional: false },
    BuiltinSlashCommand { name: "session", description: "Show session info", execution: SlashCommandExecution::Client, argument_hint: None, aliases: &[], takes_argument: false, subcommands: &[], subcommand_optional: false },
    BuiltinSlashCommand { name: "system-prompt", description: "Show the exact system prompt sent to the model", execution: SlashCommandExecution::Client, argument_hint: None, aliases: &["system"], takes_argument: false, subcommands: &[], subcommand_optional: false },
    BuiltinSlashCommand { name: "logs", description: "Show where daemon and client logs are saved", execution: SlashCommandExecution::Client, argument_hint: None, aliases: &[], takes_argument: false, subcommands: &[], subcommand_optional: false },
    BuiltinSlashCommand { name: "context", description: "Show token, cost, and context usage for agent and sub-agents", execution: SlashCommandExecution::Client, argument_hint: None, aliases: &["usage"], takes_argument: false, subcommands: &[], subcommand_optional: false },
    BuiltinSlashCommand { name: "budget", description: "Show, set or add to this session's budget", execution: SlashCommandExecution::Client, argument_hint: Some("[on|off | set|add cost= tokens= time= calls= requests= | audit]"), aliases: &[], takes_argument: true, subcommands: &[], subcommand_optional: false },
    BuiltinSlashCommand { name: "changelog", description: "Show changelog entries", execution: SlashCommandExecution::Client, argument_hint: None, aliases: &[], takes_argument: false, subcommands: &[], subcommand_optional: false },
    BuiltinSlashCommand { name: "hotkeys", description: "Show all keyboard shortcuts", execution: SlashCommandExecution::Client, argument_hint: None, aliases: &["keys"], takes_argument: false, subcommands: &[], subcommand_optional: false },
    BuiltinSlashCommand { name: "fork", description: "Create a new fork from a previous user message", execution: SlashCommandExecution::Client, argument_hint: None, aliases: &[], takes_argument: false, subcommands: &[], subcommand_optional: false },
    BuiltinSlashCommand { name: "clone", description: "Duplicate the current session at the current position", execution: SlashCommandExecution::Client, argument_hint: None, aliases: &[], takes_argument: false, subcommands: &[], subcommand_optional: false },
    BuiltinSlashCommand { name: "tree", description: "Navigate session tree (switch branches)", execution: SlashCommandExecution::Client, argument_hint: None, aliases: &[], takes_argument: false, subcommands: &[], subcommand_optional: false },
    BuiltinSlashCommand { name: "login", description: "Configure provider authentication; /login <provider> starts that provider's login (each login adds an account)", execution: SlashCommandExecution::Client, argument_hint: Some("[provider]"), aliases: &[], takes_argument: true, subcommands: &[], subcommand_optional: false },
    BuiltinSlashCommand { name: "logout", description: "Remove provider authentication; /logout <provider> [n|identity] removes one account", execution: SlashCommandExecution::Client, argument_hint: Some("[provider [n|identity]]"), aliases: &[], takes_argument: true, subcommands: &[], subcommand_optional: false },
    BuiltinSlashCommand { name: "accounts", description: "List each provider's stored accounts, the one this session uses, and usage limits", execution: SlashCommandExecution::Client, argument_hint: None, aliases: &[], takes_argument: false, subcommands: &[], subcommand_optional: false },
    BuiltinSlashCommand { name: "mcp", description: "Open the MCP connections menu (Tab filters by typed text)", execution: SlashCommandExecution::Client, argument_hint: None, aliases: &[], takes_argument: false, subcommands: &[], subcommand_optional: false },
    BuiltinSlashCommand { name: "plugins", description: "Browse and connect external services", execution: SlashCommandExecution::Client, argument_hint: Some("[search]"), aliases: &[], takes_argument: true, subcommands: &[], subcommand_optional: false },
    BuiltinSlashCommand { name: "new", description: "Start a new session, optionally named and/or with an initial prompt", execution: SlashCommandExecution::Client, argument_hint: Some("[--name \"session name\" --] [prompt]"), aliases: &["clear"], takes_argument: true, subcommands: &[], subcommand_optional: false },
    BuiltinSlashCommand { name: "compact", description: "Compact the session context; optional instructions focus the summary", execution: SlashCommandExecution::Session, argument_hint: Some("[instructions]"), aliases: &[], takes_argument: false, subcommands: &[], subcommand_optional: false },
    BuiltinSlashCommand { name: "refine", description: "Refine continual harness prompt notes, skills, subagents, and memory", execution: SlashCommandExecution::Session, argument_hint: None, aliases: &[], takes_argument: false, subcommands: &[], subcommand_optional: false },
    BuiltinSlashCommand { name: "rules", description: "Turn a complaint about an earlier response into a project rule (--global: all projects)", execution: SlashCommandExecution::Session, argument_hint: Some("[--global] <complaint>"), aliases: &[], takes_argument: true, subcommands: &[], subcommand_optional: false },
    BuiltinSlashCommand { name: "auto", description: "Toggle autonomous mode, or start it on a task", execution: SlashCommandExecution::Session, argument_hint: Some("[on|off|status|<task>]"), aliases: &["autonomous", "goal"], takes_argument: true, subcommands: &[], subcommand_optional: false },
    BuiltinSlashCommand { name: "accept", description: "Set or view the acceptance checks that must pass before a task is reported done", execution: SlashCommandExecution::Session, argument_hint: Some("[status|clear|cmd <command>|judge <condition>|until <command>|intent [on|off]|returns <n>]"), aliases: &[], takes_argument: true, subcommands: &[], subcommand_optional: false },
    BuiltinSlashCommand { name: "remind", description: "Put a reminder on the Director stack; its text leads the next continuation", execution: SlashCommandExecution::Session, argument_hint: Some("<text>"), aliases: &[], takes_argument: true, subcommands: &[], subcommand_optional: false },
    BuiltinSlashCommand { name: "force", description: "Force the next requests to call a tool until the model calls it", execution: SlashCommandExecution::Session, argument_hint: Some("<tool> [--tries <n>]"), aliases: &[], takes_argument: true, subcommands: &[], subcommand_optional: false },
    BuiltinSlashCommand { name: "dynamic-workflow", description: "Plan and run a multi-agent workflow script for a request", execution: SlashCommandExecution::Session, argument_hint: Some("[--size small|medium|large] <request>"), aliases: &["workflow", "wf"], takes_argument: true, subcommands: DYNAMIC_WORKFLOW_SUBCOMMANDS, subcommand_optional: true },
    BuiltinSlashCommand { name: "loop", description: "Toggle loop mode: the prompt is sent again after every turn. Bound it with a count N (N repeats after the first turn: N+1 turns at most) or a duration, or gate it with --until / --while: a quoted command (its exit status decides whether the next iteration runs) or the condition in words (a model judge decides; nothing of it runs). Esc suspends the loop; /loop --stop ends it", execution: SlashCommandExecution::Session, argument_hint: Some("[count|duration] [--while|--until '<cmd>'|<condition in words>] [prompt]"), aliases: &[], takes_argument: true, subcommands: &[], subcommand_optional: false },
    BuiltinSlashCommand { name: "autoresearch", description: "Run an autonomous experiment loop toward a goal: benchmark, keep only improvements", execution: SlashCommandExecution::Session, argument_hint: Some("<goal>|off|status|clear"), aliases: &["research"], takes_argument: true, subcommands: AUTORESEARCH_SUBCOMMANDS, subcommand_optional: true },
    BuiltinSlashCommand { name: "workflows", description: "Show this session's dynamic workflow runs: phases, agents, logs", execution: SlashCommandExecution::Client, argument_hint: Some("[size]"), aliases: &[], takes_argument: false, subcommands: WORKFLOWS_SUBCOMMANDS, subcommand_optional: true },
    BuiltinSlashCommand { name: "rlm-max-depth", description: "Set/view the per-chat persistent RLM max depth immediately; never interrupts or queues the running turn", execution: SlashCommandExecution::Client, argument_hint: Some("[<int> [--global]]"), aliases: &["depth"], takes_argument: true, subcommands: &[], subcommand_optional: false },
    BuiltinSlashCommand { name: "set", description: "Set a console variable for this session (--global: in the global config.cfg)", execution: SlashCommandExecution::Client, argument_hint: Some("[--global] <id> <value>"), aliases: &[], takes_argument: true, subcommands: &[], subcommand_optional: false },
    BuiltinSlashCommand { name: "toggle", description: "Flip a boolean console variable for this session", execution: SlashCommandExecution::Client, argument_hint: Some("<id>"), aliases: &[], takes_argument: true, subcommands: &[], subcommand_optional: false },
    BuiltinSlashCommand { name: "alias", description: "Define a console alias for this session", execution: SlashCommandExecution::Client, argument_hint: Some("<name> \"<commands>\""), aliases: &[], takes_argument: true, subcommands: &[], subcommand_optional: false },
    BuiltinSlashCommand { name: "cvar", description: "List the console variables, or save this session's to its agent cfg", execution: SlashCommandExecution::Client, argument_hint: Some("[save]"), aliases: &[], takes_argument: true, subcommands: &[], subcommand_optional: false },
    BuiltinSlashCommand { name: "heartbeat", description: "Set or view a persistent heartbeat; delivery defaults to steer, use --follow-up to queue; supports pause, resume, stop, and clear", execution: SlashCommandExecution::Client, argument_hint: Some("[status|pause|resume|stop|[--every <interval>] [--steer|--follow-up] <instruction>]"), aliases: &[], takes_argument: true, subcommands: &[], subcommand_optional: false },
    BuiltinSlashCommand { name: "heartbeats", description: "View and manage all user and agent heartbeats", execution: SlashCommandExecution::Client, argument_hint: None, aliases: &[], takes_argument: false, subcommands: &[], subcommand_optional: false },
    BuiltinSlashCommand { name: "agents", description: "List this session's agents: status, depth, model, and what each has worked on (@name message talks to one)", execution: SlashCommandExecution::Client, argument_hint: None, aliases: &[], takes_argument: false, subcommands: &[], subcommand_optional: false },
    BuiltinSlashCommand { name: "factory", description: "Show or set the agent factory opt-in gate (off by default)", execution: SlashCommandExecution::Client, argument_hint: Some("[on|off|status]"), aliases: &[], takes_argument: true, subcommands: &[], subcommand_optional: false },
    BuiltinSlashCommand { name: "pause", description: "Pause this session's worker: its running model request and tool calls finish, nothing new starts (any message or /resume wakes it)", execution: SlashCommandExecution::Client, argument_hint: None, aliases: &[], takes_argument: false, subcommands: &[], subcommand_optional: false },
    BuiltinSlashCommand { name: "resume", description: "Resume the paused worker; without one, open the agents view, or resume a session by id or path", execution: SlashCommandExecution::Client, argument_hint: Some("[id|path]"), aliases: &[], takes_argument: true, subcommands: &[], subcommand_optional: false },
    BuiltinSlashCommand { name: "effects", description: "List the irreversible effects that ran and the steps a crash left unknown, or correct one", execution: SlashCommandExecution::Client, argument_hint: Some("[ran|not-run <id>]"), aliases: &[], takes_argument: false, subcommands: EFFECTS_SUBCOMMANDS, subcommand_optional: true },
    BuiltinSlashCommand { name: "undo", description: "Restore the workspace to the start of the last prompt (again: the prompt before it)", execution: SlashCommandExecution::Client, argument_hint: None, aliases: &[], takes_argument: false, subcommands: &[], subcommand_optional: false },
    BuiltinSlashCommand { name: "diff", description: "Show what changed since the last prompt started (all: since the first prompt)", execution: SlashCommandExecution::Client, argument_hint: Some("[all]"), aliases: &[], takes_argument: true, subcommands: &[], subcommand_optional: false },
    BuiltinSlashCommand { name: "reload", description: "Reload keybindings, skills, prompts, and themes", execution: SlashCommandExecution::Client, argument_hint: None, aliases: &[], takes_argument: false, subcommands: &[], subcommand_optional: false },
    BuiltinSlashCommand { name: "speed", description: "Toggle footer readout of model output tok/sec (latest response and session average)", execution: SlashCommandExecution::Client, argument_hint: Some("[on|off]"), aliases: &[], takes_argument: true, subcommands: &[], subcommand_optional: false },
    BuiltinSlashCommand { name: "restart", description: "Restart Eukhe on the installed version (applies a downloaded update) and reopen this session", execution: SlashCommandExecution::Client, argument_hint: None, aliases: &[], takes_argument: false, subcommands: &[], subcommand_optional: false },
    BuiltinSlashCommand { name: "quit", description: "Quit Eukhe", execution: SlashCommandExecution::Client, argument_hint: None, aliases: &[], takes_argument: false, subcommands: &[], subcommand_optional: false },
];

/// The registry with alias resolution maps prebuilt.
pub struct SlashCommandRegistry {
    commands: &'static [BuiltinSlashCommand],
    by_name: HashMap<&'static str, &'static BuiltinSlashCommand>,
    alias_to_name: HashMap<&'static str, &'static str>,
}

impl SlashCommandRegistry {
    #[must_use]
    pub fn builtin() -> Self {
        let mut by_name = HashMap::new();
        let mut alias_to_name = HashMap::new();
        for command in CANONICAL_BUILTIN_SLASH_COMMANDS {
            by_name.insert(command.name, command);
            for alias in command.aliases {
                alias_to_name.insert(*alias, command.name);
            }
        }
        Self {
            commands: CANONICAL_BUILTIN_SLASH_COMMANDS,
            by_name,
            alias_to_name,
        }
    }

    /// Shared immutable builtin registry for read-only hot paths such as TUI rendering.
    /// `builtin()` remains available to callers that expect an owned registry.
    pub fn builtin_cached() -> &'static Self {
        static REGISTRY: std::sync::OnceLock<SlashCommandRegistry> = std::sync::OnceLock::new();
        REGISTRY.get_or_init(Self::builtin)
    }

    #[must_use]
    pub fn all(&self) -> &'static [BuiltinSlashCommand] {
        self.commands
    }

    /// Resolve an alias to its canonical name.
    #[must_use]
    pub fn resolve_name(&self, name: &str) -> Option<&'static str> {
        self.alias_to_name
            .get(name)
            .copied()
            .or_else(|| self.by_name.get(name).map(|command| command.name))
    }

    #[must_use]
    pub fn is_builtin(&self, name: &str) -> bool {
        self.by_name.contains_key(name) || self.alias_to_name.contains_key(name)
    }

    #[must_use]
    pub fn get(&self, name: &str) -> Option<&'static BuiltinSlashCommand> {
        self.resolve_name(name)
            .and_then(|name| self.by_name.get(name).copied())
    }

    /// Whether a builtin command consumes an argument (aliases included).
    /// `/clear` stays the no-argument compat alias even though `/new` takes one.
    #[must_use]
    pub fn takes_argument(&self, name: &str) -> bool {
        if name == "clear" {
            return false;
        }
        self.get(name).is_some_and(|command| command.takes_argument)
    }

    /// Parse and resolve a full input line.
    #[must_use]
    pub fn parse(&self, text: &str) -> Option<ResolvedSlashCommand> {
        let (name, args) = parse_slash_command(text)?;
        let resolved = self.resolve_name(&name)?;
        let is_alias = resolved != name;
        Some(ResolvedSlashCommand {
            name: resolved,
            original_name: name,
            is_alias,
            args,
        })
    }

    /// The suggestion candidates for a mistyped command: every canonical
    /// name and alias, in registry order (`findSlashCommandSuggestion` in
    /// core/slash-commands.ts searches this list).
    #[must_use]
    pub fn suggestion_candidates(&self) -> Vec<&'static str> {
        let mut candidates = Vec::new();
        for command in self.commands {
            candidates.push(command.name);
            candidates.extend(command.aliases.iter().copied());
        }
        candidates
    }
}

/// A parsed and resolved slash command.
#[derive(Debug, Clone, PartialEq)]
pub struct ResolvedSlashCommand {
    pub name: &'static str,
    /// The name as typed (an alias when `is_alias`).
    pub original_name: String,
    pub is_alias: bool,
    pub args: String,
}

/// Parse a `/name args` line. A leading `/` is required; the name is the
/// token up to the first whitespace separator, the rest (trimmed) is the
/// argument string.
pub fn parse_slash_command(text: &str) -> Option<(String, String)> {
    if !text.starts_with('/') {
        return None;
    }
    let rest = &text[1..];
    match rest.split_once(char::is_whitespace) {
        Some((name, args)) => Some((name.to_string(), args.trim().to_string())),
        None => Some((rest.to_string(), String::new())),
    }
}
/// One `/skill:<name>` token found in a draft (the token without its
/// leading slash, as `skill:<name>`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillInvocation<'a> {
    pub name: &'a str,
    /// Byte range of the whole `/skill:<name>` token in the scanned text.
    pub start: usize,
    pub end: usize,
}

/// The `/skill:<name>` tokens of a draft, in order. A token counts only
/// at the top level of the text: inside a double-quoted string or a
/// fenced code block it stays literal (the user quoted it, not invoked
/// it). Non-skill slash tokens (`/model`, `/compact`) never match.
#[must_use]
pub fn skill_invocations(text: &str) -> Vec<SkillInvocation<'_>> {
    let bytes = text.as_bytes();
    let mut spans = Vec::new();
    let mut fence: Option<&str> = None;
    let mut quoted = false;
    let mut escaped = false;
    let mut i = 0usize;
    while i < bytes.len() {
        if fence.is_none() && !quoted && bytes[i] == b'`' {
            let run = fence_run(bytes, i);
            // An opening run keeps its length; a lone run of 1 or 2 is
            // inline text, not a fence.
            if run >= 3 {
                fence = Some(&text[i..i + run]);
                i += run;
                continue;
            }
        } else if let Some(open) = fence {
            if bytes[i] == b'`' && text[i..].starts_with(open) {
                fence = None;
                i += open.len();
                continue;
            }
        } else if quoted {
            if escaped {
                escaped = false;
            } else if bytes[i] == b'\\' {
                escaped = true;
            } else if bytes[i] == b'"' {
                quoted = false;
            }
        } else {
            match bytes[i] {
                b'"' => quoted = true,
                b'/' if starts_skill_token(text, i) => {
                    let name_end = invocation_name_end(text, i + "skill:".len() + 1);
                    spans.push(SkillInvocation {
                        name: &text[i + "/skill:".len()..name_end],
                        start: i,
                        end: name_end,
                    });
                    i = name_end;
                    continue;
                }
                _ => {}
            }
        }
        i += 1;
    }
    spans
}

/// The run of backticks starting at `at` (a fence opens only with a run
/// of three or more).
fn fence_run(bytes: &[u8], at: usize) -> usize {
    bytes[at..].iter().take_while(|&&b| b == b'`').count()
}

fn starts_skill_token(text: &str, at: usize) -> bool {
    text[at..].starts_with("/skill:")
        && !text[..at]
            .chars()
            .next_back()
            .is_some_and(char::is_alphanumeric)
}

fn invocation_name_end(text: &str, from: usize) -> usize {
    let rest = &text[from..];
    from + rest
        .find(|c: char| c.is_whitespace() || matches!(c, '"' | ')' | '`'))
        .unwrap_or(rest.len())
}

/// Expand every [`skill_invocations`] token `resolve` knows: each known
/// name becomes the protocol string the resolver returns (the engine's
/// `<skill>` block, `eukhe_core::skills::expand_skill_command`'s output
/// shape); unknown names stay literal. The blocks join the residual
/// surrounding text (its token spans removed, whitespace collapsed) as
/// the request, `None` when no token resolved.
pub fn expand_skill_invocations(
    text: &str,
    mut resolve: impl FnMut(&str) -> Option<String>,
) -> Option<String> {
    let invocations = skill_invocations(text);
    let mut blocks = Vec::new();
    let mut resolved = Vec::new();
    for invocation in &invocations {
        if let Some(block) = resolve(invocation.name) {
            blocks.push(block);
            resolved.push(invocation.clone());
        }
    }
    if resolved.is_empty() {
        return None;
    }
    let mut request = String::new();
    let mut cursor = 0usize;
    for invocation in &resolved {
        push_words(&mut request, &text[cursor..invocation.start]);
        cursor = invocation.end;
    }
    push_words(&mut request, &text[cursor..]);
    let mut out = blocks.join("\n\n");
    if !request.is_empty() {
        out.push_str("\n\n");
        out.push_str(&request);
    }
    Some(out)
}

/// Append `text`'s words to `out`, single-spaced (the request keeps the
/// surrounding words, never the holes a token left).
fn push_words(out: &mut String, text: &str) {
    for word in text.split_ascii_whitespace() {
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(word);
    }
}

/// Levenshtein edit distance, in characters (`slashCommandEditDistance`).
/// The slash-command suggestion is the compiled core's; this one serves
/// the tool-name suggestion of eukhe-durable (`tool_unavailable_message`).
#[must_use]
pub fn edit_distance(left: &str, right: &str) -> usize {
    let left: Vec<char> = left.chars().collect();
    let right: Vec<char> = right.chars().collect();
    let mut previous: Vec<usize> = (0..=right.len()).collect();
    let mut current = vec![0usize; right.len() + 1];
    for i in 1..=left.len() {
        current[0] = i;
        for j in 1..=right.len() {
            let substitution = previous[j - 1] + usize::from(left[i - 1] != right[j - 1]);
            current[j] = (previous[j] + 1).min(current[j - 1] + 1).min(substitution);
        }
        std::mem::swap(&mut previous, &mut current);
    }
    previous[right.len()]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registry_resolves_aliases() {
        let registry = SlashCommandRegistry::builtin();
        assert_eq!(registry.resolve_name("clear"), Some("new"));
        assert_eq!(registry.resolve_name("thinking"), Some("effort"));
        assert_eq!(registry.resolve_name("usage"), Some("context"));
        assert_eq!(registry.resolve_name("rename"), Some("name"));
        assert_eq!(registry.resolve_name("side"), Some("btw"));
        assert_eq!(registry.resolve_name("autonomous"), Some("auto"));
        assert_eq!(registry.resolve_name("goal"), Some("auto"));
        assert!(registry.is_builtin("model"));
        assert!(!registry.is_builtin("nope"));
        // /clear remains the no-argument alias.
        assert!(!registry.takes_argument("clear"));
        assert!(registry.takes_argument("new"));
    }

    #[test]
    fn cached_registry_matches_owned_registry() {
        let owned = SlashCommandRegistry::builtin();
        let cached = SlashCommandRegistry::builtin_cached();
        assert!(std::ptr::eq(cached, SlashCommandRegistry::builtin_cached()));
        assert_eq!(cached.all(), owned.all());
        assert_eq!(
            cached.suggestion_candidates(),
            owned.suggestion_candidates()
        );
        for name in owned.suggestion_candidates().into_iter().chain(["unknown"]) {
            assert_eq!(cached.resolve_name(name), owned.resolve_name(name));
            assert_eq!(cached.get(name), owned.get(name));
            assert_eq!(cached.is_builtin(name), owned.is_builtin(name));
            assert_eq!(cached.takes_argument(name), owned.takes_argument(name));
            let input = format!("/{name} -- example");
            assert_eq!(cached.parse(&input), owned.parse(&input));
        }
    }

    #[test]
    fn parse_resolves_and_keeps_args() {
        let registry = SlashCommandRegistry::builtin();
        let resolved = registry.parse("/thinking high").unwrap();
        assert_eq!(resolved.name, "effort");
        assert!(resolved.is_alias);
        assert_eq!(resolved.original_name, "thinking");
        assert_eq!(resolved.args, "high");
        let plain = registry.parse("/model").unwrap();
        assert_eq!(plain.name, "model");
        assert_eq!(plain.args, "");
        assert!(registry.parse("not a command").is_none());
    }

    #[test]
    fn session_commands_execute_in_session() {
        let registry = SlashCommandRegistry::builtin();
        for name in SESSION_SLASH_COMMAND_NAMES {
            assert!(is_session_slash_command_name(name));
            assert_eq!(
                registry.get(name).unwrap().execution,
                SlashCommandExecution::Session
            );
        }
    }

    /// `/budget` runs in the client and takes its words as one argument.
    #[test]
    fn budget_is_a_client_command_with_an_argument() {
        let registry = SlashCommandRegistry::builtin();
        assert_eq!(
            (
                registry.parse("/budget set cost=2 tokens=200k"),
                registry
                    .get("budget")
                    .map(|command| (command.execution, command.takes_argument)),
            ),
            (
                Some(ResolvedSlashCommand {
                    name: "budget",
                    original_name: "budget".to_string(),
                    is_alias: false,
                    args: "set cost=2 tokens=200k".to_string(),
                }),
                Some((SlashCommandExecution::Client, true)),
            )
        );
    }

    #[test]
    fn edit_distance_counts_substitutions() {
        assert_eq!(edit_distance("abc", "abc"), 0);
        assert_eq!(edit_distance("ab", "ac"), 1);
        assert_eq!(edit_distance("", "abc"), 3);
    }

    fn block(name: &str) -> String {
        format!("<skill name=\"{name}\" location=\"/{name}/SKILL.md\">\nDo it.\n</skill>")
    }

    /// A mid-text `/skill:<name>` token expands: the block replaces the
    /// token and the surrounding words become the request.
    #[test]
    fn a_mid_text_skill_token_expands() {
        let text = "please use /skill:brainstorm to plan this";
        let expanded = expand_skill_invocations(text, |name| Some(block(name))).expect("expands");
        assert!(expanded.starts_with("<skill name=\"brainstorm\""));
        let request = expanded
            .rsplit_once("</skill>")
            .map(|(_, rest)| rest.trim())
            .expect("block then request");
        assert_eq!(request, "please use to plan this");
    }

    /// Every skill token in one draft expands, in order.
    #[test]
    fn multiple_skill_tokens_expand() {
        let spans = skill_invocations("a /skill:one b /skill:two c");
        assert_eq!(
            spans.iter().map(|s| s.name).collect::<Vec<_>>(),
            ["one", "two"]
        );
        let expanded =
            expand_skill_invocations("a /skill:one b /skill:two c", |name| Some(block(name)))
                .expect("expands");
        assert_eq!(
            expanded.matches("<skill name=").count(),
            2,
            "both blocks: {expanded}"
        );
        assert!(expanded.ends_with("a b c"));
    }

    /// A token inside a quoted string or a fenced code block stays
    /// literal; an unknown skill name stays literal too.
    #[test]
    fn quoted_fenced_and_unknown_tokens_stay_literal() {
        let text = "say \"/skill:quoted\" then\n```sh\n/skill:fenced\n```\nend /skill:known";
        let spans = skill_invocations(text);
        assert_eq!(spans.len(), 1);
        assert_eq!(spans[0].name, "known");
        let expanded =
            expand_skill_invocations("talk to /skill:gone about it", |name| match name {
                "gone" => None,
                other => Some(block(other)),
            });
        assert_eq!(expanded, None, "an unknown token never expands");
    }

    /// Non-skill slash commands mid-text stay literal.
    #[test]
    fn non_skill_slash_commands_mid_text_stay_literal() {
        assert_eq!(skill_invocations("run /model then /compact it").len(), 0);
    }
}
