//! Package update flow: match configured packages by identity, probe npm
//! versions and git upstreams, and reinstall moved packages; plus the
//! startup-notice update check.

use anyhow::{bail, Result};

use super::manager::{entry_source, source_identity, PackageManager, ProgressAction};
use super::npm;
use super::source::{parse_source, NpmSource, ParsedSource, UserOrProject};

struct UpdateTarget<'a, T> {
    source: &'a str,
    parsed: T,
    scope: UserOrProject,
}

impl PackageManager {
    /// Update configured packages. With a source, only packages with the same
    /// identity update; an unknown source is an error with a suggestion.
    ///
    /// # Errors
    ///
    /// Returns an error when a given source matches no configured package,
    /// or when a package's update or reinstall fails.
    pub fn update(&mut self, source: Option<&str>) -> Result<()> {
        let identity = source.map(|source| source_identity(&parse_source(source), self.cwd()));
        let configured = self.effective_packages();
        let mut sources = Vec::new();
        for (scope, entries) in configured {
            let base = self.base_dir_for_scope(scope);
            for entry in entries {
                let candidate = entry_source(entry).unwrap_or_default();
                if identity
                    .as_ref()
                    .is_none_or(|key| source_identity(&parse_source(candidate), &base) == *key)
                {
                    sources.push((candidate, scope));
                }
            }
        }
        if let Some(source) = source.filter(|_| sources.is_empty()) {
            let entries = configured.into_iter().flat_map(|(_, entries)| entries);
            bail!(Self::build_no_matching_package_message(source, entries));
        }
        if super::is_offline_mode_enabled() {
            return Ok(());
        }

        // Validate every selected source before any probes or installs.
        let mut npm_candidates = Vec::new();
        let mut git_candidates = Vec::new();
        for (source, scope) in sources {
            match parse_source(source)? {
                ParsedSource::Local(_) => {}
                ParsedSource::Npm(parsed) if parsed.pinned => {}
                ParsedSource::Git(parsed) if parsed.pinned => {}
                ParsedSource::Npm(parsed) => npm_candidates.push(UpdateTarget {
                    source,
                    parsed,
                    scope,
                }),
                ParsedSource::Git(parsed) => git_candidates.push(UpdateTarget {
                    source,
                    parsed,
                    scope,
                }),
            }
        }

        // Probe each npm package; missing or unreadable versions always update.
        let (user_batch, project_batch): (Vec<_>, Vec<_>) = npm_candidates
            .into_iter()
            .filter(|candidate| self.should_update_npm_source(&candidate.parsed, candidate.scope))
            .partition(|candidate| candidate.scope == UserOrProject::User);
        self.update_npm_batch(&user_batch, UserOrProject::User)?;
        self.update_npm_batch(&project_batch, UserOrProject::Project)?;

        for candidate in git_candidates {
            self.with_progress(
                ProgressAction::Update,
                candidate.source,
                format!("Updating {}...", candidate.source),
                || {
                    let npm_command = self.settings_npm_command();
                    super::git::update_git(
                        &candidate.parsed,
                        candidate.scope.into(),
                        self.cwd(),
                        self.agent_dir(),
                        npm_command.as_deref(),
                    )
                },
            )?;
        }
        Ok(())
    }

    fn should_update_npm_source(&self, source: &NpmSource, scope: UserOrProject) -> bool {
        let root = self.global_npm_root().unwrap_or_default();
        let installed_path = npm::npm_install_path(source, scope.into(), self.cwd(), &root);
        let installed_version = if installed_path.exists() {
            npm::installed_npm_version(&installed_path)
        } else {
            None
        };
        let Some(installed_version) = installed_version else {
            return true;
        };
        // Preserve the existing update policy when the lookup fails.
        self.latest_npm_version(&source.name).ok() != Some(installed_version)
    }

    /// One batched npm install per scope, labeled with the single source or
    /// the scope-wide label.
    fn update_npm_batch(
        &self,
        sources: &[UpdateTarget<'_, NpmSource>],
        scope: UserOrProject,
    ) -> Result<()> {
        if sources.is_empty() {
            return Ok(());
        }
        let batch_label;
        let source_label = if let [single] = sources {
            single.source
        } else {
            batch_label = format!("{} npm packages", scope.as_str());
            &batch_label
        };
        let specs: Vec<String> = sources
            .iter()
            .map(|candidate| format!("{}@latest", candidate.parsed.name))
            .collect();
        self.with_progress(
            ProgressAction::Update,
            source_label,
            format!("Updating {source_label}..."),
            || self.install_npm_batch(&specs, scope),
        )
    }

    /// `No matching package found for <source>` with the configured source the
    /// input most plausibly meant, if any.
    fn build_no_matching_package_message<'a>(
        source: &str,
        configured: impl Iterator<Item = &'a serde_json::Value>,
    ) -> String {
        let trimmed = source.trim();
        for candidate in configured.filter_map(entry_source) {
            let matches = match parse_source(candidate) {
                Ok(ParsedSource::Npm(parsed)) => trimmed == parsed.name || trimmed == parsed.spec,
                Ok(ParsedSource::Git(parsed)) => {
                    let shorthand = format!("{}/{}", parsed.host, parsed.path);
                    trimmed == shorthand
                        || parsed
                            .r#ref
                            .is_some_and(|r| trimmed == format!("{shorthand}@{r}"))
                }
                Ok(ParsedSource::Local(_)) | Err(_) => false,
            };
            if matches {
                return format!(
                    "No matching package found for {source}. Did you mean {candidate}?"
                );
            }
        }
        format!("No matching package found for {source}")
    }
}
