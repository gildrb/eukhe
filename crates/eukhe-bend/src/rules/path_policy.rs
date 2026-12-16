//! The compiled path policy and own rules share one component vocabulary
//! per request. Resolution belongs to the caller: a loop stays a loop.

use std::collections::HashMap;
use std::ffi::OsStr;
use std::path::{Component, Path, PathBuf};

use eukhe_types::path_policy::{OwnPath, OwnRule, PathClass, PathPolicy, PathRule, RealPath};

use crate::wire::{Reader, WireError, Writer};
use crate::Entry;

#[derive(Default)]
pub(super) struct Names<'a> {
    ids: HashMap<&'a OsStr, u64>,
    fields: Vec<u64>,
}

impl<'a> Names<'a> {
    fn id(&mut self, name: &'a OsStr) -> u64 {
        let next = u64::try_from(self.ids.len()).unwrap_or(u64::MAX);
        *self.ids.entry(name).or_insert(next)
    }

    // Intern root first, emit deepest first. Flat lists reserve zero for
    // the end of each row; the resolved path uses the raw ids instead.
    fn path(&mut self, path: &'a Path, base: u64) {
        let start = self.fields.len();
        for part in path.components() {
            if !matches!(part, Component::RootDir) {
                let id = self.id(part.as_os_str());
                self.fields.push(id + base);
            }
        }
        self.fields[start..].reverse();
    }

    fn write(&mut self, writer: &mut Writer) {
        writer.list(&self.fields, |w, &field| {
            w.nat(field);
        });
        self.fields.clear();
    }

    fn paths(&mut self, writer: &mut Writer, paths: &'a [PathBuf]) {
        for path in paths {
            self.path(path, 1);
            self.fields.push(0);
        }
        self.write(writer);
    }

    fn rule(&mut self, tag: u64, path: &'a Path) {
        self.fields.push(tag + 1);
        self.path(path, 1);
        self.fields.push(0);
    }

    pub(super) fn own(&mut self, writer: &mut Writer, rules: &'a [OwnRule]) {
        for rule in rules {
            match &rule.path {
                OwnPath::Tree(path) => self.rule(0, path),
                OwnPath::Dir(path) => self.rule(1, path),
            }
        }
        self.write(writer);
    }

    fn protected(&mut self, writer: &mut Writer, rules: &'a [PathRule]) {
        for rule in rules {
            match rule {
                PathRule::Tree(path) => self.rule(0, path),
                PathRule::Dir(path) => self.rule(1, path),
                PathRule::Named(name) => {
                    let id = self.id(name);
                    self.fields.extend([3, id + 1, 0]);
                }
            }
        }
        self.write(writer);
    }

    pub(super) fn resolved(mut self, writer: &mut Writer, path: &'a Path) {
        self.path(path, 0);
        self.write(writer);
    }
}

pub(super) fn read_class(reader: &mut Reader<'_>) -> Result<PathClass, WireError> {
    reader.choice(
        "a path class",
        &[
            PathClass::Inside,
            PathClass::Outside,
            PathClass::Protected,
            PathClass::Secret,
        ],
    )
}

/// The resolved path's class and whether it is or contains a secret.
#[must_use]
pub fn judge(policy: &PathPolicy, resolved: &RealPath) -> (PathClass, bool) {
    let mut names = Names::default();
    let mut writer = Writer::new();
    names.paths(&mut writer, policy.roots());
    names.protected(&mut writer, policy.protected());
    names.paths(&mut writer, policy.secret());
    names.resolved(&mut writer, resolved.path());
    writer.bool(resolved.looped());
    Entry::PathPolicy.evaluate(&mut writer, |reader| {
        Ok((read_class(reader)?, reader.bool()?))
    })
}
