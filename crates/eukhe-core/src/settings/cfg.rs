//! The cfg files of the settings: command scripts in
//! the cvar language (`eukhe_types::cvar`) beside `settings.json`.
//!
//! - `config.cfg` (global `<agentDir>/config.cfg`, then the project's
//!   `<cwd>/.eukhe/config.cfg`): the config layer over `settings.json`.
//!   The project file follows the project's trust like its
//!   `settings.json` (an untrusted project's withheld keys do not apply)
//!   and never sets a Global cvar.
//! - `subagent.cfg`, `agents/<agent>.cfg`: profiles
//!   ([`SettingsManager::read_profile`](super::SettingsManager::read_profile)).

use std::fmt::Write as _;

use eukhe_types::cvar::{parse_script, render_list, Aliases, Binds, Command};
use serde_json::Value;

use super::cvar::{
    document_sets, registry, value_text, CvarError, CvarScope, Cvars, Decl, Set, Target,
};
use super::load::{load_document, single_setting};
use super::manager::SettingsError;
use super::storage::{SettingsScope, SettingsStorage};
use super::trust::{effective_project, TrustLevel};
use super::types::{document_value, Settings};

#[cfg(test)]
mod tests;

/// The config layer's cfg file.
pub(super) const CONFIG_CFG: &str = "config.cfg";

/// The settings document of a scope, as diagnostics name it.
pub(super) const SETTINGS_JSON: &str = "settings.json";

/// Where the sets of a config layer come from: `[0, document)` from the
/// `settings.json` documents, `[document, global_cfg)` from the global
/// `config.cfg`, the rest from the project `config.cfg`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct ConfigBounds {
    pub(super) document: usize,
    pub(super) global_cfg: usize,
}

/// The config layer of one load: the cvars over `settings.json` and the
/// config cfg files, their aliases, and what did not apply.
pub(super) struct ConfigLayer {
    pub(super) cvars: Cvars,
    pub(super) aliases: Aliases,
    pub(super) errors: Vec<SettingsError>,
    /// Keys of the project `config.cfg` the project's trust withheld.
    pub(super) withheld: Vec<String>,
    /// Where the sets of `cvars.config()` come from.
    pub(super) bounds: ConfigBounds,
}

/// A failed command of cfg file `name` as a settings error.
pub(super) fn cfg_error(scope: SettingsScope, name: &str, error: &CvarError) -> SettingsError {
    SettingsError {
        scope,
        message: format!("{name}: {error}"),
    }
}

/// An absent script is skipped; an unreadable one names its file.
pub(super) fn read_script(
    storage: &dyn SettingsStorage,
    scope: SettingsScope,
    name: &str,
) -> Result<Option<String>, SettingsError> {
    storage
        .read_cfg(scope, name)
        .map_err(|error| SettingsError {
            scope,
            message: format!("{name}: {error:#}"),
        })
}

/// Run the cfg script `text` into `cvars` at `target`; the failures, as
/// settings errors of cfg file `name`.
pub(super) fn run_script(
    cvars: &mut Cvars,
    target: Target,
    text: &str,
    aliases: &mut Aliases,
    scope: SettingsScope,
    name: &str,
) -> Vec<SettingsError> {
    let (commands, parse_errors) = parse_script(text);
    // A `bind` in a settings cfg is not a key bind of any client (binds.cfg
    // holds those): it is dropped.
    let mut binds = Binds::default();
    let failures = cvars.execute(target, &commands, aliases, &mut binds);
    parse_errors
        .into_iter()
        .map(CvarError::Parse)
        .chain(failures)
        .map(|error| cfg_error(scope, name, &error))
        .collect()
}

/// The base of every config layer: the `settings.json` documents (`merged`
/// for Local cvars, `global` alone for Global ones), then the global
/// `config.cfg` over them. Returns the cvars, how many sets the documents
/// contributed, and an unreadable cfg file (a load error, recorded in
/// `errors` too: its writers refuse it as well,
/// `SettingsStorage::with_cfg_lock`). The cfg's aliases land in `aliases`
/// and its failures in `errors`.
fn document_layer(
    storage: &dyn SettingsStorage,
    merged: &Settings,
    global: &Settings,
    aliases: &mut Aliases,
    errors: &mut Vec<SettingsError>,
) -> (Cvars, usize, Option<SettingsError>) {
    let registry = registry();
    let mut cvars = Cvars::new(
        registry,
        document_sets(registry, &document_value(merged), &document_value(global)),
    );
    let document = cvars.config().0.len();
    let unreadable = match read_script(storage, SettingsScope::Global, CONFIG_CFG) {
        Ok(Some(text)) => {
            errors.extend(run_script(
                &mut cvars,
                Target::Config,
                &text,
                aliases,
                SettingsScope::Global,
                CONFIG_CFG,
            ));
            None
        }
        Ok(None) => None,
        Err(error) => Some(error),
    };
    if let Some(error) = &unreadable {
        errors.push(error.clone());
    }
    (cvars, document, unreadable)
}

/// The list value of cvar `decl` in the global layer alone (the
/// `trustedProjects` reader: trust must be known before the project
/// layers). The cfg's errors are recorded by [`config_layer`], which reads
/// the same file.
pub(super) fn global_list(
    storage: &dyn SettingsStorage,
    global: &Settings,
    decl: &Decl,
) -> Result<Vec<String>, SettingsError> {
    let (cvars, _, unreadable) = document_layer(
        storage,
        global,
        global,
        &mut Aliases::default(),
        &mut Vec::new(),
    );
    // An unreadable cfg file leaves the global layer unknown: no value of
    // it is trusted.
    if let Some(error) = unreadable {
        return Err(error);
    }
    Ok(cvars.list(decl))
}

/// The config layer: `settings.json` (`merged` for Local cvars, `global`
/// for Global ones), then the global `config.cfg`, then the sets of the
/// project `config.cfg` that are Local and that the project's trust lets
/// apply (each checked as if the project's `settings.json` held it). The
/// project file's aliases apply only to a trusted project.
pub(super) fn config_layer(
    storage: &dyn SettingsStorage,
    global: &Settings,
    merged: &Settings,
    trust: TrustLevel,
) -> ConfigLayer {
    let registry = registry();
    let mut aliases = Aliases::default();
    let mut errors = Vec::new();
    let mut withheld = Vec::new();
    let (mut cvars, document, _) =
        document_layer(storage, merged, global, &mut aliases, &mut errors);
    // A project cfg file that exists but cannot be read is a load error.
    let read = |scope: SettingsScope, errors: &mut Vec<SettingsError>| {
        read_script(storage, scope, CONFIG_CFG).unwrap_or_else(|error| {
            errors.push(error);
            None
        })
    };
    let bounds = ConfigBounds {
        document,
        global_cfg: cvars.config().0.len(),
    };
    // A project scope that is the global one applied above, once.
    if !storage.project_is_global() {
        if let Some(text) = read(SettingsScope::Project, &mut errors) {
            let mut project_aliases = aliases.clone();
            errors.extend(run_script(
                &mut cvars,
                Target::Config,
                &text,
                &mut project_aliases,
                SettingsScope::Project,
                CONFIG_CFG,
            ));
            // Execute the entire script before filtering: a toggle can
            // depend on a preceding set even when that set is withheld.
            let mut config = cvars.into_config();
            for set in config.0.split_off(bounds.global_cfg) {
                match project_set(&set, trust) {
                    ProjectSet::Applies => config.0.push(set),
                    ProjectSet::Global => errors.push(SettingsError {
                        scope: SettingsScope::Project,
                        message: format!(
                        "{CONFIG_CFG}: `{}` is a Global cvar: only the global {CONFIG_CFG} sets it",
                        set.id
                    ),
                    }),
                    ProjectSet::Withheld(key) => {
                        if !withheld.contains(&key) {
                            withheld.push(key);
                        }
                    }
                    ProjectSet::Unfit => errors.push(SettingsError {
                        scope: SettingsScope::Project,
                        message: format!(
                            "{CONFIG_CFG}: `{} {}` is not a value settings.json holds",
                            set.id,
                            value_text(&set.value)
                        ),
                    }),
                }
            }
            cvars = Cvars::new(registry, config);
            match trust {
                TrustLevel::Trusted => aliases = project_aliases,
                TrustLevel::Untrusted => {
                    if project_aliases != aliases {
                        withheld.push(format!("{CONFIG_CFG} aliases"));
                    }
                }
            }
        }
    }
    ConfigLayer {
        cvars,
        aliases,
        errors,
        withheld,
        bounds,
    }
}

/// What becomes of one set of the project `config.cfg`.
enum ProjectSet {
    Applies,
    /// A Global cvar: only the global config sets it.
    Global,
    /// The project's trust withholds this top-level key.
    Withheld(String),
    /// The value has the cvar's type but `settings.json` cannot hold it.
    Unfit,
}

/// The set as the project's `settings.json` would hold it: the document
/// `{a: {b: value}}` of set `a.b`, through the lenient load and the
/// project's trust, must give back the same set.
fn project_set(set: &Set, trust: TrustLevel) -> ProjectSet {
    let registry = registry();
    let Some(decl) = registry.find(&set.id) else {
        return ProjectSet::Unfit;
    };
    if decl.scope == CvarScope::Global {
        return ProjectSet::Global;
    }
    let document = single_setting(set.id.split('.'), &set.value);
    let loaded = load_document(&document).settings;
    let (kept, ignored) = effective_project(&loaded, trust);
    if let Some(key) = ignored.into_iter().next() {
        return ProjectSet::Withheld(key);
    }
    let kept = serde_json::to_value(kept).unwrap_or(Value::Null);
    if document_sets(registry, &kept, &Value::Null).0.contains(set) {
        ProjectSet::Applies
    } else {
        ProjectSet::Unfit
    }
}

/// `command` sets or toggles cvar `id`.
fn writes(command: &Command, id: &str) -> bool {
    match command {
        Command::Set { id: target, .. } | Command::Toggle { id: target } => target == id,
        Command::Alias { .. }
        | Command::Bind { .. }
        | Command::Action { .. }
        | Command::Run { .. } => false,
    }
}

/// `content` (a cfg script) with `sets` written in: the last set of each
/// id replaces, in place, the first line that sets or toggles it; every
/// other set or toggle of the id goes (a line of several commands keeps
/// the others); a set of an id no line holds is appended. Lines that do
/// not parse, comments, and every other command stay as they are.
pub(super) fn replace_sets(content: &str, sets: &[Set]) -> String {
    let mut changes: Vec<(&str, Option<&Set>)> = Vec::new();
    for set in sets {
        match changes.iter_mut().find(|(id, _)| *id == set.id) {
            Some((_, pending)) => *pending = Some(set),
            None => changes.push((&set.id, Some(set))),
        }
    }
    rewrite_sets(content, changes)
}

pub(super) fn remove_sets(content: &str, decls: &[&Decl]) -> String {
    rewrite_sets(content, decls.iter().map(|decl| (decl.id, None)).collect())
}

/// Remove every command writing a changed id. Its replacement, if any,
/// is consumed on the first matching line, in change order.
fn rewrite_sets(content: &str, mut changes: Vec<(&str, Option<&Set>)>) -> String {
    let mut out = String::new();
    let mut replacements = Vec::new();
    for line in content.lines() {
        let (mut commands, parse_errors) = parse_script(line);
        let original = commands.len();
        if parse_errors.is_empty() {
            for (id, pending) in &mut changes {
                let before = commands.len();
                commands.retain(|command| !writes(command, id));
                if commands.len() < before {
                    replacements.extend(pending.take());
                }
            }
        }
        if commands.len() == original {
            out.push_str(line);
            out.push('\n');
            continue;
        }
        if !commands.is_empty() {
            let _ = writeln!(out, "{}", render_list(&commands));
        }
        for set in replacements.drain(..) {
            set.write_line(&mut out);
        }
    }
    for set in changes.into_iter().filter_map(|(_, pending)| pending) {
        set.write_line(&mut out);
    }
    out
}
