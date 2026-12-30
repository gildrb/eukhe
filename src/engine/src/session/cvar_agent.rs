use eukhe_chord::context::Context;
use eukhe_chord::json::{from_json, to_json, JsonValue};
use eukhe_durable::documents::{DocDefinition, RewindableConversationDoc};
use eukhe_durable::harness::Conversation;
use eukhe_durable::session::SessionResult;
use eukhe_durable::types::{DocumentReader, DocumentReaderExt, RewindableFork};
use eukhe_types::cvar::{parse_list, render_list, Aliases, Command, ParseError};
use serde::{Deserialize, Serialize};

use crate::resources::settings::cvar::{
  registry, AgentLayer, CvarError, CvarWriteError, Decl, Flag, Set, Sets,
};
use crate::resources::settings::{SettingsError, SettingsManager, SettingsScope};
use crate::session::open::EukheSession;

const SUBAGENT_CFG: &str = "subagent.cfg";
const ROOT_AGENT: &str = "main";

#[derive(Debug, Clone, PartialEq)]
pub enum CvarAgent {
  Root,
  Subagent {
    inherited: Vec<AgentLayer>,
    name: Option<String>,
  },
}

impl CvarAgent {
  #[must_use]
  pub fn name(&self) -> Option<&str> {
    let name = match self {
      CvarAgent::Root => Some(ROOT_AGENT),
      CvarAgent::Subagent { name, .. } => name.as_deref(),
    };
    name.filter(|&name| {
      !name.is_empty() && !matches!(name, "." | "..") && !name.contains(['/', '\\', '\0'])
    })
  }

  #[must_use]
  pub fn profile_files(&self) -> Vec<String> {
    let mut files = match self {
      CvarAgent::Root => Vec::new(),
      CvarAgent::Subagent { .. } => vec![SUBAGENT_CFG.to_string()],
    };
    if let Some(name) = self.name() {
      files.push(format!(
        "{}/{name}.cfg",
        crate::resources::settings::PROFILE_DIR
      ));
    }
    files
  }

  #[must_use]
  pub fn inherited(&self) -> &[AgentLayer] {
    match self {
      CvarAgent::Root => &[],
      CvarAgent::Subagent { inherited, .. } => inherited,
    }
  }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AliasEntry {
  pub name: String,
  pub body: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct AgentState {
  #[serde(default)]
  pub sets: Sets,
  #[serde(default)]
  pub aliases: Vec<AliasEntry>,
}

impl AgentState {
  #[must_use]
  pub fn new(sets: &Sets, aliases: &Aliases) -> Self {
    let mut kept: Vec<Set> = Vec::with_capacity(sets.0.len());
    for set in &sets.0 {
      kept.retain(|known| known.id != set.id);
      kept.push(set.clone());
    }
    Self {
      sets: Sets(kept),
      aliases: aliases
        .iter()
        .map(|(name, body)| AliasEntry {
          name: name.to_string(),
          body: render_list(body),
        })
        .collect(),
    }
  }

  #[must_use]
  pub fn alias_table(&self) -> (Aliases, Vec<SettingsError>) {
    let mut aliases = Aliases::default();
    let mut errors = Vec::new();
    for entry in &self.aliases {
      (parse_list(&entry.body)).map_or_else(
        |kind| {
          errors.push(SettingsError {
            scope: SettingsScope::Global,
            message: format!(
              "agent state: alias `{}` does not parse: {}",
              entry.name,
              ParseError { line: 1, kind }
            ),
          });
        },
        |body| aliases.define(entry.name.clone(), body),
      );
    }
    (aliases, errors)
  }
}

pub static AGENT_DOC: RewindableConversationDoc<AgentState> = {
  let Ok(token) = RewindableConversationDoc::define(
    DocDefinition {
      kind: "eukhe.cvar.agent",
      version: 1,
      initial: AgentState::default,
      migrate: None,
      checkpoint_when: Some(|_, _, _| true),
    },
    RewindableFork::AsOf,
  ) else {
    panic!("eukhe.cvar.agent has a valid version");
  };
  token
};

/// # Errors
pub async fn read_agent_state(
  reader: &(impl DocumentReader + ?Sized),
  conversation: &Conversation,
  cx: &Context,
) -> SessionResult<AgentState> {
  let value = reader
    .snapshot(&AGENT_DOC, conversation.id(), cx)
    .await?
    .unwrap_or_default();
  Ok(from_json(&JsonValue::Object(value))?)
}

/// # Errors
async fn write_agent_state(
  conversation: &Conversation,
  state: &AgentState,
  cx: &Context,
) -> SessionResult<()> {
  let id = conversation.id();
  let sets = to_json(&state.sets)?;
  let aliases = to_json(&state.aliases)?;
  conversation
    .commit(
      move |tx| async move {
        let draft = tx.doc(&AGENT_DOC, id).await?;
        draft.set("sets", sets)?;
        draft.set("aliases", aliases)?;
        Ok(())
      },
      cx,
    )
    .await
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CvarLineScope {
  Session,
  Global,
}

#[derive(Debug, thiserror::Error)]
pub enum CvarLineError {
  #[error(transparent)]
  Cvar(CvarError),
  #[error("`{command}` does not apply to the global config: only `set` and `toggle` do")]
  NotGlobal { command: String },
  #[error("this agent has no name: it has no agents/<name>.cfg to save to")]
  Unnamed,
  #[error("{0}")]
  Io(String),
}

impl From<CvarWriteError> for CvarLineError {
  fn from(error: CvarWriteError) -> Self {
    match error {
      CvarWriteError::Cvar(error) => CvarLineError::Cvar(error),
      CvarWriteError::Io(message) => CvarLineError::Io(message),
    }
  }
}

/// # Errors
#[tracing::instrument(skip(session, cx))]
pub async fn run_cvar_line(
  session: &EukheSession,
  line: &str,
  scope: CvarLineScope,
  cx: &Context,
) -> Result<Vec<Set>, CvarLineError> {
  let commands = parse_list(line)
    .map_err(|kind| CvarLineError::Cvar(CvarError::Parse(ParseError { line: 1, kind })))?;
  let manager = apply_commands(session, commands, scope, cx).await?;
  Ok(manager.cvars().replicated())
}

/// # Errors
#[tracing::instrument(skip(session, decl, value, cx), fields(id = decl.id))]
pub async fn set_cvar(
  session: &EukheSession,
  decl: &Decl,
  value: &str,
  scope: CvarLineScope,
  cx: &Context,
) -> Result<(), CvarLineError> {
  let set = Command::Set {
    id: decl.id.to_owned(),
    value: value.to_owned(),
  };
  apply_commands(session, [set], scope, cx).await?;
  Ok(())
}

async fn apply_commands(
  session: &EukheSession,
  commands: impl AsRef<[Command]> + Send + 'static,
  scope: CvarLineScope,
  cx: &Context,
) -> Result<std::sync::Arc<SettingsManager>, CvarLineError> {
  let settings = &session.deps().settings;
  let _gate = session.cvar_gate().lock().await;
  match scope {
    CvarLineScope::Global => {
      if let Some(command) = commands
        .as_ref()
        .iter()
        .find(|command| !matches!(command, Command::Set { .. } | Command::Toggle { .. }))
      {
        return Err(CvarLineError::NotGlobal {
          command: command.to_string(),
        });
      }
      let global = std::sync::Arc::clone(settings);
      tokio::task::spawn_blocking(move || global.run_global(commands.as_ref()))
        .await
        .map_err(|error| {
          CvarLineError::Io(format!("the global write did not finish: {error}"))
        })??;
    }
    CvarLineScope::Session => {
      if let Some(state) = settings
        .plan(commands.as_ref())
        .map_err(CvarLineError::Cvar)?
      {
        write_agent_state(&session.main(), &state, cx)
          .await
          .map_err(|error| CvarLineError::Io(error.to_string()))?;
        settings.set_agent_state(state);
      }
    }
  }
  Ok(settings.manager())
}

/// # Errors
#[tracing::instrument(skip(session))]
pub async fn save_agent_cfg(session: &EukheSession) -> Result<(), CvarLineError> {
  let settings = &session.deps().settings;
  let _gate = session.cvar_gate().lock().await;
  let agent = settings.agent();
  let Some(name) = agent.name() else {
    return Err(::core::convert::Into::into(CvarLineError::Unnamed));
  };
  let sets = settings
    .agent_state()
    .sets
    .written(registry(), Flag::Persist);
  let mut manager = SettingsManager::create(settings.cwd(), settings.agent_dir());
  manager.write_agent_cfg(name, &sets)?;
  Ok(())
}

/// # Errors
pub(crate) async fn load_agent_state(session: &EukheSession, cx: &Context) -> SessionResult<()> {
  let _gate = session.cvar_gate().lock().await;
  let state = read_agent_state(session.harness(), &session.main(), cx).await?;
  session.deps().settings.set_agent_state(state);
  Ok(())
}

#[cfg(test)]
mod tests;
