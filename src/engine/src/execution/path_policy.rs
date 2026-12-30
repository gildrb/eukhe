use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, PoisonError};

use eukhe_docs::{Access, AccessGate, AccessRefusal};
use eukhe_types::effects::EffectClass;
use eukhe_types::path_policy::{
  OwnKind, OwnPath, OwnRule, OwnWrite, PathClass, PathPolicy, PathRule, RealPath,
};
use eukhe_types::shell::ShellEffects;

use eukhe_chord::context::Context;
use eukhe_durable::types::ConversationId;

use crate::acceptance::protected_files;
use crate::execution::editor_permission::{self, EDITOR_REFUSED};
use crate::resources::settings::{resolve_session_dir, CONFIG_DIR_NAME, PROFILE_DIR};
use crate::session::settings::EukheSettings;
use crate::session::state_list::{state_list, Install, StateKind, StatePart};
use crate::session::{EditorPermissionSink, HostDeps};

const SESSIONS_ARCHIVE: &str = "sessions-archive";

const HOME_SECRETS: &[&str] = &[
  ".ssh",
  ".azure",
  ".config/gcloud",
  ".config/gh",
  ".docker/config.json",
  ".kube",
  ".gnupg",
  ".password-store",
  ".local/share/keyrings",
  ".netrc",
  ".git-credentials",
  ".npmrc",
  ".pypirc",
  ".cargo/credentials",
  ".cargo/credentials.toml",
];

const SECRET_ENV: &[&str] = &["CLOUDSDK_CONFIG"];

pub(crate) struct Layout<'a> {
  pub(crate) agent_dir: &'a Path,
  pub(crate) settings: &'a EukheSettings,
  pub(crate) home: Option<&'a Path>,
  pub(crate) executable: Option<&'a Path>,
  pub(crate) path: Option<&'a OsStr>,
  pub(crate) env: &'a dyn Fn(&str) -> Option<OsString>,
  pub(crate) protect: &'a [PathBuf],
}

pub(crate) fn policy(layout: &Layout<'_>, workspace: &Path) -> PathPolicy {
  let mut protected = vec![
    PathRule::Tree(layout.agent_dir.join(PROFILE_DIR)),
    PathRule::Tree(layout.settings.cwd().join(CONFIG_DIR_NAME)),
    PathRule::Named(OsString::from(CONFIG_DIR_NAME)),
    PathRule::Named(OsString::from(".git")),
  ];
  let mut secret = Vec::new();
  let state = state_list(&Install {
    agent_dir: layout.agent_dir,
    home: layout.home,
    executable: layout.executable,
    cwd: workspace,
    env: layout.env,
  });
  for StatePart { kind, path } in state {
    match kind {
      StateKind::AgentDir | StateKind::WorkRoot | StateKind::Executables => {
        protected.push(PathRule::Dir(path));
      }
      StateKind::RunDir | StateKind::AutoStart => protected.push(PathRule::Tree(path)),
      StateKind::Credentials => secret.push(path),
    }
  }
  protected.extend(
    layout
      .settings
      .watched()
      .iter()
      .cloned()
      .map(PathRule::Tree),
  );
  protected.extend(
    layout
      .path
      .into_iter()
      .flat_map(std::env::split_paths)
      .filter(|dir| dir.is_absolute())
      .map(PathRule::Dir),
  );

  secret.extend(
    layout
      .home
      .into_iter()
      .flat_map(|home| HOME_SECRETS.iter().map(|entry| home.join(entry))),
  );
  secret.extend(
    SECRET_ENV
      .iter()
      .filter_map(|name| (layout.env)(name))
      .filter(|value| !value.is_empty())
      .map(|value| workspace.join(value)),
  );
  let mut roots = vec![workspace.to_path_buf()];
  let temp = std::env::temp_dir();
  if temp != workspace {
    roots.push(temp);
  }
  eukhe_platform::path_policy::resolve_policy(roots, protected, secret, own(layout))
}

fn own(layout: &Layout<'_>) -> Vec<OwnRule> {
  let rule = |path, kind| OwnRule { path, kind };
  let sessions = resolve_session_dir(None, &layout.settings.manager(), layout.agent_dir)
    .map_or_else(|_| layout.agent_dir.join("sessions"), |dir| dir.path);
  let mut own = vec![
    rule(
      OwnPath::Dir(layout.agent_dir.to_path_buf()),
      OwnKind::Config,
    ),
    rule(
      OwnPath::Tree(layout.agent_dir.join(PROFILE_DIR)),
      OwnKind::Config,
    ),
    rule(
      OwnPath::Tree(layout.agent_dir.join("locks")),
      OwnKind::SessionRecord,
    ),
  ];
  own.extend(
    layout
      .settings
      .watched()
      .iter()
      .map(|file| rule(OwnPath::Tree(file.clone()), OwnKind::Config)),
  );
  let default_sessions = layout.agent_dir.join("sessions");
  let configured_elsewhere = sessions != default_sessions;
  own.push(rule(OwnPath::Tree(sessions), OwnKind::SessionRecord));
  if configured_elsewhere {
    own.push(rule(
      OwnPath::Tree(default_sessions),
      OwnKind::SessionRecord,
    ));
  }
  own.push(rule(
    OwnPath::Tree(layout.agent_dir.join(SESSIONS_ARCHIVE)),
    OwnKind::SessionRecord,
  ));
  own.extend(
    layout
      .protect
      .iter()
      .map(|file| rule(OwnPath::Tree(file.clone()), OwnKind::CheckFile)),
  );
  own
}

pub(crate) fn session_policy(
  agent_dir: &Path,
  settings: &EukheSettings,
  workspace: &Path,
  protect: &[PathBuf],
) -> PathPolicy {
  let home = eukhe_platform::home_dir();
  let executable = std::env::current_exe().ok();
  let path = std::env::var_os("PATH");
  policy(
    &Layout {
      agent_dir,
      settings,
      home: home.as_deref(),
      executable: executable.as_deref(),
      path: path.as_deref(),
      env: &|name| std::env::var_os(name),
      protect,
    },
    workspace,
  )
}

pub(crate) async fn call_policy(
  deps: &HostDeps,
  conversation_id: Option<ConversationId>,
  workspace: &Path,
  cx: &Context,
) -> PathPolicy {
  let mut protect = Vec::new();
  if let Some(harness) = deps.harness.get() {
    let root = deps.harness.root().map(|root| root.id());
    let mut conversations: Vec<ConversationId> = conversation_id.into_iter().collect();
    conversations.extend(root.filter(|root| Some(*root) != conversation_id));
    for conversation in conversations {
      (protected_files(&harness, conversation, &deps.cwd, cx).await).map_or_else(
        |error| tracing::warn!(%error, "the protected files of a check are unread"),
        |files| protect.extend(files),
      );
    }
  }
  session_policy(&deps.agent_dir, &deps.settings, workspace, &protect)
}

fn effects(access: Access, judged: eukhe_shell::paths::Judged) -> ShellEffects {
  match access {
    Access::Search if judged.holds_secret => ShellEffects::read_of(PathClass::Secret),
    Access::Read | Access::List | Access::Search => ShellEffects::read_of(judged.class),
    Access::Write => ShellEffects::write_to(judged.class),
  }
}

pub(crate) struct DocumentsGate {
  pub(crate) policy: PathPolicy,
  pub(crate) editor: Option<EditorAsk>,
}

pub(crate) struct EditorAsk {
  pub(crate) sink: EditorPermissionSink,
  pub(crate) call: Option<String>,
  pub(crate) prefix: String,
  pub(crate) asked: AtomicU64,
  pub(crate) runtime: tokio::runtime::Handle,
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum DocumentsRefusal {
  #[error("({}) refused: {own}", effects.names())]
  Own {
    effects: ShellEffects,
    own: OwnWrite,
  },
  #[error("({}) refused: {EDITOR_REFUSED}", effects.names())]
  Editor { effects: ShellEffects },
}

fn access_command(access: Access, real: &RealPath) -> String {
  let verb = match access {
    Access::Read => "read",
    Access::List => "list",
    Access::Search => "search",
    Access::Write => "write",
  };
  eukhe_shell::visible(&format!("{verb} {}", real.path().display()))
}

impl AccessGate for DocumentsGate {
  fn check(&self, access: Access, real: &RealPath, _display: &str) -> Result<(), AccessRefusal> {
    if self.editor.is_none() && access != Access::Write {
      return Ok(());
    }
    self.allowed_effects(access, real).map(drop)
  }
}

impl DocumentsGate {
  fn allowed_effects(
    &self,
    access: Access,
    real: &RealPath,
  ) -> Result<ShellEffects, AccessRefusal> {
    let judged = eukhe_shell::paths::judge(&self.policy, real);
    let effects = effects(access, judged);
    if access == Access::Write {
      if let Some(own) = eukhe_shell::paths::own_write(&self.policy, real, judged.class) {
        return Err(AccessRefusal::new(DocumentsRefusal::Own { effects, own }));
      }
    }
    let Some(editor) = &self.editor else {
      return Ok(effects);
    };
    let asked = editor.asked.fetch_add(1, Ordering::Relaxed);
    let allowed = editor.runtime.block_on(editor_permission::allows(
      Some(std::sync::Arc::clone(&editor.sink)),
      format!("{}:fs{asked}", editor.prefix),
      editor.call.clone(),
      access_command(access, real),
      EffectClass::of_shell(effects),
    ));
    if allowed {
      Ok(effects)
    } else {
      Err(AccessRefusal::new(DocumentsRefusal::Editor { effects }))
    }
  }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AccessRan {
  pub(crate) command: String,
  pub(crate) classes: Vec<EffectClass>,
}

pub(crate) struct RecordingGate {
  gate: DocumentsGate,
  ran: Mutex<Vec<AccessRan>>,
}

impl RecordingGate {
  pub(crate) fn new(gate: DocumentsGate) -> Self {
    Self {
      gate,
      ran: Mutex::new(Vec::new()),
    }
  }

  pub(crate) fn into_ran(self) -> Vec<AccessRan> {
    self
      .ran
      .into_inner()
      .unwrap_or_else(PoisonError::into_inner)
  }
}

impl AccessGate for RecordingGate {
  fn check(&self, access: Access, real: &RealPath, _display: &str) -> Result<(), AccessRefusal> {
    let classes = EffectClass::of_shell(self.gate.allowed_effects(access, real)?);
    if eukhe_bend::rules::irreversible::is_irreversible(&classes) {
      self
        .ran
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .push(AccessRan {
          command: access_command(access, real),
          classes,
        });
    }
    Ok(())
  }
}

#[cfg(test)]
mod tests;
