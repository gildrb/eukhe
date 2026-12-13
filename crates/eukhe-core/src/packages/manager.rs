//! `PackageManager`: install/remove/list/update of package sources against
//! the settings store.
//!
//! Scope semantics: `user` sources install into the agent directory and
//! global npm root; `project` sources install under the project config dir
//! (`.eukhe`) and install into the project npm prefix. Local sources
//! bind directly by path and persist relative to their settings base.

use std::path::{Path, PathBuf};

use anyhow::{bail, Result};

use super::git;
use super::npm;
pub use super::source::UserOrProject;
use super::source::{parse_source, NpmSource, ParsedSource, SourceScope};
use crate::settings::SettingsManager;

/// Progress actions reported to the callback.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProgressAction {
    Install,
    Remove,
    Update,
    Clone,
}

/// Progress event kinds (`start`/`complete`/`error` in the TS surface).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProgressEventKind {
    Start,
    Complete,
    Error,
}

/// One progress event from an install/remove/update operation.
#[derive(Debug, Clone)]
pub struct ProgressEvent {
    pub kind: ProgressEventKind,
    pub action: ProgressAction,
    pub source: String,
    pub message: Option<String>,
}

/// Listing needs a successful npm root probe. Resource resolution and
/// updates still look for packages when that probe fails.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum NpmRoot {
    Required,
    AllowEmpty,
}

/// A configured package from user or project settings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfiguredPackage {
    pub source: String,
    pub scope: UserOrProject,
    /// True when the settings entry is the object (filter) form.
    pub filtered: bool,
    pub installed_path: Option<PathBuf>,
}

/// A package with an available update (startup notices).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackageUpdate {
    pub source: String,
    pub display_name: String,
    /// "npm" | "git"
    pub kind: &'static str,
    pub scope: UserOrProject,
}

/// Progress sink for install/remove/update operations.
type ProgressCallback = Box<dyn Fn(&ProgressEvent) + Send>;

/// Built-in skills directory selection: the packaged layout, disabled
/// entirely, or an explicit directory.
#[derive(Debug, Clone, Default)]
pub enum BundledSkillsDir {
    /// Exe-adjacent `skills/` (the packaged layout).
    #[default]
    Packaged,
    /// Built-in skills disabled (tests, embedded hosts).
    Disabled,
    /// An explicit directory.
    Directory(PathBuf),
}

/// Construction options for [`PackageManager`].
pub struct PackageManagerOptions {
    pub cwd: PathBuf,
    pub agent_dir: PathBuf,
    pub settings: SettingsManager,
    /// Built-in skills directory (default: the packaged layout).
    pub bundled_skills_dir: BundledSkillsDir,
    /// Extra force-exclude patterns for built-in skills (e.g. `-<server>/SKILL.md`
    /// overrides from integrations the user is not logged into).
    pub extra_builtin_skill_overrides: Vec<String>,
}

/// The package manager. Owns a settings manager; mutates the `packages`
/// arrays in the user or project scope, and resolves session resources.
pub struct PackageManager {
    cwd: PathBuf,
    agent_dir: PathBuf,
    settings: SettingsManager,
    progress: Option<ProgressCallback>,
    /// `None` disables built-in skills entirely.
    bundled_skills_dir: Option<PathBuf>,
    extra_builtin_skill_overrides: Vec<String>,
}

impl PackageManager {
    pub fn new(
        cwd: impl Into<PathBuf>,
        agent_dir: impl Into<PathBuf>,
        settings: SettingsManager,
    ) -> Self {
        Self::with_options(PackageManagerOptions {
            cwd: cwd.into(),
            agent_dir: agent_dir.into(),
            settings,
            bundled_skills_dir: BundledSkillsDir::Packaged,
            extra_builtin_skill_overrides: Vec::new(),
        })
    }

    #[must_use]
    pub fn with_options(options: PackageManagerOptions) -> Self {
        let bundled_skills_dir = match options.bundled_skills_dir {
            BundledSkillsDir::Packaged => Some(super::get_bundled_skills_dir()),
            BundledSkillsDir::Disabled => None,
            BundledSkillsDir::Directory(dir) => Some(dir),
        };
        Self {
            cwd: options.cwd,
            agent_dir: options.agent_dir,
            settings: options.settings,
            progress: None,
            bundled_skills_dir,
            extra_builtin_skill_overrides: options.extra_builtin_skill_overrides,
        }
    }

    #[must_use]
    pub fn settings(&self) -> &SettingsManager {
        &self.settings
    }

    /// Reload both settings scopes from storage (resolve reads live settings).
    ///
    /// # Errors
    ///
    /// Returns an error when the settings storage cannot be reloaded.
    pub fn reload_settings(&mut self) -> Result<()> {
        self.settings.reload()
    }

    pub(super) fn cwd(&self) -> &std::path::Path {
        &self.cwd
    }

    pub(super) fn agent_dir(&self) -> &std::path::Path {
        &self.agent_dir
    }

    pub(super) fn settings_npm_command(&self) -> Option<Vec<String>> {
        self.settings.get_npm_command()
    }

    /// Built-in skills directory; `None` when disabled.
    pub(super) fn bundled_skills_dir(&self) -> Option<&PathBuf> {
        self.bundled_skills_dir.as_ref()
    }

    /// Settings flag: load built-in skills (default true).
    pub(super) fn enable_builtin_skills(&self) -> bool {
        self.settings.get_enable_builtin_skills()
    }

    /// Extra force-exclude patterns for built-in skills.
    pub(super) fn extra_builtin_skill_overrides(&self) -> &[String] {
        &self.extra_builtin_skill_overrides
    }

    pub fn set_progress_callback(&mut self, callback: ProgressCallback) {
        self.progress = Some(callback);
    }

    pub(super) fn with_progress(
        &self,
        action: ProgressAction,
        source: &str,
        message: String,
        operation: impl FnOnce() -> Result<()>,
    ) -> Result<()> {
        let Some(callback) = &self.progress else {
            return operation();
        };
        let mut event = ProgressEvent {
            kind: ProgressEventKind::Start,
            action,
            source: source.to_string(),
            message: Some(message),
        };
        callback(&event);
        let result = operation();
        (event.kind, event.message) = match &result {
            Ok(()) => (ProgressEventKind::Complete, None),
            Err(error) => (ProgressEventKind::Error, Some(error.to_string())),
        };
        callback(&event);
        result
    }

    /// Install a source and add it to settings.
    ///
    /// # Errors
    ///
    /// Returns an error when the installation fails; settings are only
    /// updated when it succeeds.
    pub fn install_and_persist(&mut self, source: &str, scope: UserOrProject) -> Result<()> {
        self.install(source, scope)?;
        self.add_source_to_settings(source, scope)?;
        Ok(())
    }

    /// Install a source into its scope-appropriate location.
    ///
    /// # Errors
    ///
    /// Returns an error when the source is invalid, when the npm or git
    /// install fails, or when a local source path does not exist.
    pub fn install(&mut self, source: &str, scope: UserOrProject) -> Result<()> {
        let parsed = parse_source(source)?;
        self.with_progress(
            ProgressAction::Install,
            source,
            format!("Installing {source}..."),
            || match &parsed {
                ParsedSource::Npm(npm_source) => {
                    // A direct project install probes the configured npm command
                    // before bootstrapping its prefix. Updates already probed it.
                    if scope == UserOrProject::Project {
                        self.global_npm_root()?;
                    }
                    self.install_npm_batch(std::slice::from_ref(&npm_source.spec), scope)
                }
                ParsedSource::Git(git_source) => git::install_git(
                    git_source,
                    SourceScope::from(scope),
                    &self.cwd,
                    &self.agent_dir,
                    self.settings.get_npm_command().as_deref(),
                ),
                ParsedSource::Local(local) => {
                    let resolved = Self::resolve_path_from_base(&local.path, &self.cwd);
                    if !resolved.exists() {
                        bail!("Path does not exist: {}", resolved.display());
                    }
                    Ok(())
                }
            },
        )
    }

    /// Remove a source's installed files.
    ///
    /// # Errors
    ///
    /// Returns an error when the source is invalid or when the npm uninstall
    /// or git removal fails. Local sources have no installed files and
    /// always succeed.
    pub fn remove(&mut self, source: &str, scope: UserOrProject) -> Result<()> {
        let parsed = parse_source(source)?;
        self.with_progress(
            ProgressAction::Remove,
            source,
            format!("Removing {source}..."),
            || match &parsed {
                ParsedSource::Npm(npm_source) => self.uninstall_npm(npm_source, scope),
                ParsedSource::Git(git_source) => git::remove_git(
                    git_source,
                    SourceScope::from(scope),
                    &self.cwd,
                    &self.agent_dir,
                ),
                ParsedSource::Local(_) => Ok(()),
            },
        )
    }

    /// Remove a source and drop it from settings; false when the source was
    /// not configured (the CLI reports "No matching package found").
    ///
    /// # Errors
    ///
    /// Returns an error when the removal fails; settings are only updated
    /// when it succeeds.
    pub fn remove_and_persist(&mut self, source: &str, scope: UserOrProject) -> Result<bool> {
        self.remove(source, scope)?;
        self.remove_source_from_settings(source, scope)
    }

    /// Add a source to settings; false when an equivalent source is already
    /// configured.
    ///
    /// # Errors
    ///
    /// The settings file cannot be read, parsed or written, or a higher
    /// layer sets `packages`.
    pub fn add_source_to_settings(&mut self, source: &str, scope: UserOrProject) -> Result<bool> {
        let current = self.document_packages_for_scope(scope);
        let parsed = parse_source(source);
        let base = self.base_dir_for_scope(scope);
        let identity = source_identity(&parsed, &self.cwd);
        if current
            .iter()
            .any(|entry| entry_identity(entry, &base) == identity)
        {
            return Ok(false);
        }
        let normalized = if matches!(parsed, Ok(ParsedSource::Local(_))) {
            let resolved = Self::resolve_path_from_base(source, &self.cwd);
            super::resource_config::relative_path(&base, &resolved)
        } else {
            source.to_string()
        };
        let mut next = current.to_vec();
        next.push(serde_json::Value::String(normalized));
        self.set_packages_for_scope(scope, next)?;
        Ok(true)
    }

    /// Drop a source from settings; true when a matching entry was removed.
    ///
    /// # Errors
    ///
    /// The settings file cannot be read, parsed or written, or a higher
    /// layer sets `packages`.
    pub fn remove_source_from_settings(
        &mut self,
        source: &str,
        scope: UserOrProject,
    ) -> Result<bool> {
        let current = self.document_packages_for_scope(scope);
        let base = self.base_dir_for_scope(scope);
        let identity = source_identity(&parse_source(source), &self.cwd);
        let next: Vec<_> = current
            .iter()
            .filter(|entry| entry_identity(entry, &base) != identity)
            .cloned()
            .collect();
        if next.len() == current.len() {
            return Ok(false);
        }
        self.set_packages_for_scope(scope, next)?;
        Ok(true)
    }

    /// Configured packages across both scopes (user first), as the
    /// documents list them (an untrusted project's withheld packages too).
    #[must_use]
    pub fn list_configured_packages(&self) -> Vec<ConfiguredPackage> {
        let mut packages = Vec::new();
        for scope in [UserOrProject::User, UserOrProject::Project] {
            for entry in self.document_packages_for_scope(scope) {
                let source = entry_source(entry).unwrap_or_default().to_string();
                let installed_path = self.get_installed_path(&source, scope);
                packages.push(ConfiguredPackage {
                    source,
                    scope,
                    filtered: entry.is_object(),
                    installed_path,
                });
            }
        }
        packages
    }

    /// Absolute install location for a configured source, when present
    /// (invalid sources have none).
    #[must_use]
    pub fn get_installed_path(&self, source: &str, scope: UserOrProject) -> Option<PathBuf> {
        let parsed = parse_source(source).ok()?;
        let path = self.package_path(&parsed, scope, NpmRoot::Required).ok()?;
        path.exists().then_some(path)
    }

    pub(super) fn package_path(
        &self,
        source: &ParsedSource,
        scope: UserOrProject,
        npm_root: NpmRoot,
    ) -> Result<PathBuf> {
        match source {
            ParsedSource::Npm(source) => {
                let root = self.global_npm_root();
                let root = if npm_root == NpmRoot::Required {
                    root?
                } else {
                    root.unwrap_or_default()
                };
                Ok(npm::npm_install_path(
                    source,
                    scope.into(),
                    &self.cwd,
                    &root,
                ))
            }
            ParsedSource::Git(source) => {
                git::git_install_path(source, scope.into(), &self.cwd, &self.agent_dir)
            }
            ParsedSource::Local(local) => Ok(Self::resolve_path_from_base(
                &local.path,
                &self.base_dir_for_scope(scope),
            )),
        }
    }

    // -- scoped settings helpers --------------------------------------------

    /// Effective packages, user first. Untrusted project entries are withheld.
    pub(super) fn effective_packages(&self) -> [(UserOrProject, &[serde_json::Value]); 2] {
        [
            (UserOrProject::User, self.settings.global_settings()),
            (UserOrProject::Project, self.settings.project_settings()),
        ]
        .map(|(scope, settings)| (scope, settings.packages.as_deref().unwrap_or_default()))
    }

    /// The packages a scope's document lists, withheld or not: what the
    /// configured list shows and the base an add/remove rewrites, so the
    /// edit never drops entries.
    fn document_packages_for_scope(&self, scope: UserOrProject) -> &[serde_json::Value] {
        let settings = match scope {
            UserOrProject::User => self.settings.global_settings(),
            UserOrProject::Project => self.settings.project_document(),
        };
        settings.packages.as_deref().unwrap_or_default()
    }

    fn set_packages_for_scope(
        &mut self,
        scope: UserOrProject,
        packages: Vec<serde_json::Value>,
    ) -> Result<()> {
        let scope = match scope {
            UserOrProject::User => crate::settings::SettingsScope::Global,
            UserOrProject::Project => crate::settings::SettingsScope::Project,
        };
        self.settings.set_scope_packages(scope, packages)
    }

    pub(super) fn base_dir_for_scope(&self, scope: UserOrProject) -> PathBuf {
        match scope {
            UserOrProject::Project => self.cwd.join(super::CONFIG_DIR_NAME),
            UserOrProject::User => self.agent_dir.clone(),
        }
    }

    pub(super) fn resolve_path_from_base(input: &str, base: &Path) -> PathBuf {
        let trimmed = input.trim();
        if let Some(path) = expand_tilde(trimmed) {
            return path;
        }
        super::source::lexical_resolve(base, trimmed)
    }

    // -- npm ------------------------------------------------------------------

    pub(super) fn global_npm_root(&self) -> Result<PathBuf> {
        // The configured command can change when settings reload.
        let configured = self.settings.get_npm_command();
        let (program, args) = npm::npm_command(configured.as_deref());
        npm::discover_global_npm_root(program, args)
    }

    fn uninstall_npm(&self, source: &NpmSource, scope: UserOrProject) -> Result<()> {
        if scope == UserOrProject::User {
            return self.run_npm_command(&["uninstall", "-g", &source.name]);
        }
        let install_root = npm::project_npm_root(&self.cwd);
        if !install_root.exists() {
            return Ok(());
        }
        let install_root_str = install_root.display().to_string();
        self.run_npm_command(&["uninstall", &source.name, "--prefix", &install_root_str])
    }

    /// `npm view <name> version --json`.
    pub(super) fn latest_npm_version(&self, name: &str) -> Result<String> {
        let configured = self.settings_npm_command();
        let (program, args) = npm::npm_command(configured.as_deref());
        npm::latest_npm_version(program, args, name)
    }

    /// Batched npm install (`install -g specs` / project `--prefix` install).
    pub(super) fn install_npm_batch(&self, specs: &[String], scope: UserOrProject) -> Result<()> {
        let mut args = Vec::with_capacity(specs.len() + 3);
        args.push("install");
        let prefix;
        if scope == UserOrProject::User {
            args.push("-g");
            args.extend(specs.iter().map(String::as_str));
        } else {
            let install_root = npm::project_npm_root(&self.cwd);
            npm::ensure_npm_project(&install_root)?;
            prefix = install_root.display().to_string();
            args.extend(specs.iter().map(String::as_str));
            args.extend(["--prefix", &prefix]);
        }
        self.run_npm_command(&args)
    }

    fn run_npm_command(&self, args: &[&str]) -> Result<()> {
        let configured = self.settings.get_npm_command();
        let (program, prefix) = npm::npm_command(configured.as_deref());
        super::process::run_command(program, &npm::argv(prefix, args), None)
    }
}

/// A settings `packages` entry: a plain source string or the filter object
/// form (`{ source, skills?, prompts?, themes? }`).
pub(super) fn entry_source(entry: &serde_json::Value) -> Option<&str> {
    entry
        .as_str()
        .or_else(|| entry.get("source").and_then(serde_json::Value::as_str))
}

fn entry_identity(entry: &serde_json::Value, base: &Path) -> String {
    source_identity(&parse_source(entry_source(entry).unwrap_or_default()), base)
}

/// Versions and refs do not distinguish packages. Local paths are relative
/// to the caller's cwd for input, or to the settings document for entries.
pub(super) fn source_identity(
    parsed: &Result<ParsedSource, super::SourceParseError>,
    base: &Path,
) -> String {
    match parsed {
        Ok(ParsedSource::Npm(npm)) => format!("npm:{}", npm.name),
        Ok(ParsedSource::Git(git)) => format!("git:{}/{}", git.host, git.path),
        Ok(ParsedSource::Local(local)) => {
            let path = PackageManager::resolve_path_from_base(&local.path, base);
            format!("local:{}", path.display())
        }
        Err(error) => format!("invalid:{}", error.input),
    }
}

/// Expand `~`/`~/` against the home directory (a tilde path is absolute).
fn expand_tilde(input: &str) -> Option<PathBuf> {
    let home = eukhe_types::platform::home_dir()?;
    input
        .strip_prefix('~')
        .map(|rest| super::home_path(home, rest))
}
#[cfg(test)]
mod tests {
    use super::*;

    fn setup() -> (tempfile::TempDir, PackageManager) {
        let dir = tempfile::tempdir().unwrap();
        let agent_dir = dir.path().join("agent");
        let cwd = dir.path().join("cwd");
        std::fs::create_dir_all(&agent_dir).unwrap();
        std::fs::create_dir_all(&cwd).unwrap();
        let settings = SettingsManager::create(&cwd, &agent_dir);
        let manager = PackageManager::new(&cwd, &agent_dir, settings);
        (dir, manager)
    }

    fn read_settings(dir: &tempfile::TempDir) -> serde_json::Value {
        serde_json::from_str(
            &std::fs::read_to_string(dir.path().join("agent").join("settings.json")).unwrap(),
        )
        .unwrap()
    }

    fn make_pkg(dir: &tempfile::TempDir, relative: &str) -> std::path::PathBuf {
        let pkg = dir.path().join("cwd").join(relative);
        std::fs::create_dir_all(pkg.join("skills")).unwrap();
        std::fs::write(
            pkg.join("package.json"),
            r#"{"name":"pkg","version":"1.0.0"}"#,
        )
        .unwrap();
        pkg
    }

    #[test]
    fn install_and_remove_local_round_trip() {
        let (dir, mut manager) = setup();
        make_pkg(&dir, "local-pkg");

        manager
            .install_and_persist("./local-pkg", UserOrProject::User)
            .unwrap();

        // Settings store the path relative to the agent dir.
        let settings = read_settings(&dir);
        assert_eq!(
            settings["packages"],
            serde_json::json!(["../cwd/local-pkg"])
        );

        // list shows the resolved install path.
        let configured = manager.list_configured_packages();
        assert_eq!(configured.len(), 1);
        assert_eq!(configured[0].source, "../cwd/local-pkg");
        assert_eq!(configured[0].scope, UserOrProject::User);
        assert!(!configured[0].filtered);
        assert_eq!(
            configured[0].installed_path.as_deref(),
            Some(dir.path().join("cwd").join("local-pkg").as_path())
        );

        // Remove by the equivalent absolute form and confirm the round trip.
        assert!(manager
            .remove_and_persist(
                &dir.path()
                    .join("cwd")
                    .join("local-pkg")
                    .display()
                    .to_string(),
                UserOrProject::User
            )
            .unwrap());
        assert_eq!(manager.list_configured_packages().len(), 0);
        assert_eq!(read_settings(&dir)["packages"], serde_json::json!([]));

        // Removing again is not a match.
        assert!(!manager
            .remove_and_persist("./local-pkg", UserOrProject::User)
            .unwrap());
    }

    #[test]
    fn installing_missing_local_path_fails() {
        let (dir, mut manager) = setup();
        let error = manager
            .install_and_persist("./no-such-pkg", UserOrProject::User)
            .unwrap_err();
        assert_eq!(
            error.to_string(),
            format!(
                "Path does not exist: {}",
                dir.path().join("cwd").join("no-such-pkg").display()
            )
        );
        assert_eq!(manager.list_configured_packages().len(), 0);
    }

    #[test]
    fn duplicate_installs_are_settings_noops() {
        let (dir, mut manager) = setup();
        make_pkg(&dir, "dup-pkg");
        manager
            .install_and_persist("./dup-pkg", UserOrProject::User)
            .unwrap();
        manager
            .install_and_persist("./dup-pkg", UserOrProject::User)
            .unwrap();
        let settings = read_settings(&dir);
        assert_eq!(settings["packages"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn project_scope_persists_against_project_settings_base() {
        let (dir, mut manager) = setup();
        make_pkg(&dir, "project-pkg");
        manager
            .install_and_persist("./project-pkg", UserOrProject::Project)
            .unwrap();
        let project = serde_json::from_str::<serde_json::Value>(
            &std::fs::read_to_string(
                dir.path()
                    .join("cwd")
                    .join(crate::settings::CONFIG_DIR_NAME)
                    .join("settings.json"),
            )
            .unwrap(),
        )
        .unwrap();
        assert_eq!(project["packages"], serde_json::json!(["../project-pkg"]));
        // Global settings are never created by a project-scoped install.
        assert!(!dir.path().join("agent").join("settings.json").exists());

        let configured = manager.list_configured_packages();
        assert_eq!(configured.len(), 1);
        assert_eq!(configured[0].scope, UserOrProject::Project);
    }

    #[test]
    fn equivalent_local_path_forms_remove_by_identity() {
        let (dir, mut manager) = setup();
        make_pkg(&dir, "remove-pkg");
        manager
            .install_and_persist("./remove-pkg", UserOrProject::User)
            .unwrap();
        // A trailing slash resolves to the same identity.
        assert!(manager
            .remove_and_persist("./remove-pkg/", UserOrProject::User)
            .unwrap());
    }

    #[test]
    fn filtered_entries_list_and_remove_by_source() {
        let (dir, mut manager) = setup();
        std::fs::create_dir_all(dir.path().join("agent")).unwrap();
        std::fs::write(
            dir.path().join("agent").join("settings.json"),
            r#"{"packages": [{"source": "./filtered-pkg", "skills": ["skills/*.md"]}]}"#,
        )
        .unwrap();
        manager.settings.reload().unwrap();
        let configured = manager.list_configured_packages();
        assert_eq!(configured.len(), 1);
        assert!(configured[0].filtered);
        assert_eq!(configured[0].source, "./filtered-pkg");

        // Settings-local paths match by their settings-base resolution, not
        // the cwd resolution: the cwd form does not match (TS parity), the
        // absolute equivalent does.
        assert!(!manager
            .remove_source_from_settings("./filtered-pkg", UserOrProject::User)
            .unwrap());
        let agent_local = dir.path().join("agent").join("filtered-pkg");
        assert!(manager
            .remove_source_from_settings(&agent_local.display().to_string(), UserOrProject::User)
            .unwrap());
        assert_eq!(manager.list_configured_packages().len(), 0);
    }

    #[test]
    fn progress_events_report_start_and_error() {
        let (_dir, mut manager) = setup();
        let events = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let sink = std::sync::Arc::clone(&events);
        manager.set_progress_callback(Box::new(move |event| {
            sink.lock().unwrap().push((
                event.kind,
                event.action,
                event.source.clone(),
                event.message.clone(),
            ));
        }));
        let error = manager
            .install_and_persist("./no-such-pkg", UserOrProject::User)
            .unwrap_err();
        assert_ne!(error.to_string().len(), 0);
        let events = events.lock().unwrap();
        assert_eq!(events[0].0, ProgressEventKind::Start);
        assert_eq!(events[0].1, ProgressAction::Install);
        assert_eq!(events[0].3.as_deref(), Some("Installing ./no-such-pkg..."));
        assert_eq!(events[1].0, ProgressEventKind::Error);
    }
}
