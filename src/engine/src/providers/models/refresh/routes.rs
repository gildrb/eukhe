use std::collections::BTreeSet;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError, Weak};

use eukhe_ai::capabilities::ListedModel;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::providers::auth::accounts::Account;
use crate::resources::settings::storage::{FileSettingsStorage, SettingsScope, SettingsStorage};

const FILE: &str = "model-routes.json";
const MAX_SERVED: usize = 256;
const MAX_ACCOUNTS: usize = 32;
const MAX_MODELS: usize = 2048;

type Tag = u128;

fn tag(provider: &str, value: &str) -> Tag {
  let mut hash = Sha256::new();
  hash.update(provider);
  hash.update([0xff]);
  hash.update(value);
  let mut bytes = [0; 16];
  bytes.copy_from_slice(&hash.finalize()[..16]);
  Tag::from_be_bytes(bytes)
}

#[derive(Default, Deserialize, Serialize)]
struct Routes {
  served: Vec<(Tag, Tag)>,
  listed: Vec<(Tag, BTreeSet<Tag>)>,
}

fn parse(text: &str) -> Routes {
  serde_json::from_str::<Routes>(text)
    .ok()
    .filter(|routes| {
      routes.served.len() <= MAX_SERVED
        && routes.listed.len() <= MAX_ACCOUNTS
        && routes.listed.iter().all(|(_, ids)| ids.len() <= MAX_MODELS)
    })
    .unwrap_or_default()
}

fn lookup<T>(entries: &[(Tag, T)], key: Tag) -> Option<&T> {
  entries.iter().find(|(k, _)| *k == key).map(|(_, v)| v)
}

fn remember<T>(entries: &mut Vec<(Tag, T)>, key: Tag, value: T, cap: usize) {
  entries.retain(|(k, _)| *k != key);
  entries.insert(0, (key, value));
  entries.truncate(cap);
}

#[derive(Default, PartialEq, Eq)]
enum Revision {
  #[default]
  Missing,
  File {
    dev: u64,
    ino: u64,
    len: u64,
    modified: (i64, i64),
    changed: (i64, i64),
  },
  Written([u8; 32]),
}

impl Revision {
  fn read(path: &Path) -> std::io::Result<Self> {
    let Some(meta) = eukhe_platform::fs::missing(std::fs::metadata(path))? else {
      return Ok(Self::Missing);
    };
    Ok(Self::File {
      dev: meta.dev(),
      ino: meta.ino(),
      len: meta.len(),
      modified: (meta.mtime(), meta.mtime_nsec()),
      changed: (meta.ctime(), meta.ctime_nsec()),
    })
  }
}

#[derive(Default)]
struct Snapshot {
  revision: Revision,
  routes: Routes,
}

impl Snapshot {
  fn refresh(&mut self, path: &Path, current: Option<&str>) {
    let Ok(revision) = Revision::read(path) else {
      return;
    };
    if revision == self.revision {
      return;
    }
    if revision == Revision::Missing {
      *self = Self::default();
      return;
    }
    let text;
    let current = if let Some(current) = current {
      current
    } else {
      let Ok(contents) = std::fs::read_to_string(path) else {
        return;
      };
      text = contents;
      &text
    };
    let unchanged =
      matches!(&self.revision, Revision::Written(hash) if hash[..] == Sha256::digest(current)[..]);
    if !unchanged {
      self.routes = parse(current);
    }
    self.revision = revision;
  }
}

struct Cache {
  dir: PathBuf,
  path: PathBuf,
  snapshot: Mutex<Snapshot>,
}

pub(crate) struct ModelRoutes(Arc<Cache>);

impl ModelRoutes {
  pub(crate) fn new(agent_dir: &Path) -> Self {
    static LIVE: Mutex<Vec<Weak<Cache>>> = Mutex::new(Vec::new());
    let mut live = LIVE.lock().unwrap_or_else(PoisonError::into_inner);
    live.retain(|entry| entry.strong_count() > 0);
    if let Some(cache) = live
      .iter()
      .filter_map(Weak::upgrade)
      .find(|c| c.dir == agent_dir)
    {
      return Self(cache);
    }
    let cache = Arc::new(Cache {
      dir: agent_dir.to_owned(),
      path: agent_dir.join(FILE),
      snapshot: Mutex::default(),
    });
    live.push(Arc::downgrade(&cache));
    Self(cache)
  }

  pub(crate) fn preferred<'a>(
    &self,
    provider: &str,
    model: &str,
    accounts: &'a [Account],
  ) -> Option<&'a Account> {
    let mut snapshot = self
      .0
      .snapshot
      .lock()
      .unwrap_or_else(PoisonError::into_inner);
    snapshot.refresh(&self.0.path, None);
    let routes = &snapshot.routes;
    let model = tag(provider, model);
    let served = lookup(&routes.served, model);
    let mut listed = None;
    for account in accounts.iter().filter(|a| !a.identity.trim().is_empty()) {
      let id = tag(provider, &account.identity);
      if served == Some(&id) {
        return Some(account);
      }
      if listed.is_none() && lookup(&routes.listed, id).is_some_and(|ids| ids.contains(&model)) {
        listed = Some(account);
      }
    }
    listed
  }

  pub(crate) fn served(&self, provider: &str, model: &str, identity: &str) {
    if identity.trim().is_empty() {
      return;
    }
    let model = tag(provider, model);
    let id = tag(provider, identity);
    let mut snapshot = self
      .0
      .snapshot
      .lock()
      .unwrap_or_else(PoisonError::into_inner);
    if lookup(&snapshot.routes.served, model) == Some(&id) {
      snapshot.refresh(&self.0.path, None);
      if lookup(&snapshot.routes.served, model) == Some(&id) {
        return;
      }
    }
    self.update(&mut snapshot, |routes| {
      if lookup(&routes.served, model) != Some(&id) {
        remember(&mut routes.served, model, id, MAX_SERVED);
      }
    });
  }

  pub(crate) fn listed(&self, provider: &str, listings: &[(String, Vec<ListedModel>)]) {
    let mut snapshot = self
      .0
      .snapshot
      .lock()
      .unwrap_or_else(PoisonError::into_inner);
    self.update(&mut snapshot, |routes| {
      for (identity, models) in listings.iter().filter(|(id, _)| !id.trim().is_empty()) {
        let ids = models
          .iter()
          .take(MAX_MODELS)
          .map(|m| tag(provider, &m.id))
          .collect();
        remember(
          &mut routes.listed,
          tag(provider, identity),
          ids,
          MAX_ACCOUNTS,
        );
      }
    });
  }

  fn update(&self, snapshot: &mut Snapshot, edit: impl FnOnce(&mut Routes)) {
    let storage = FileSettingsStorage::new(&self.0.dir, &self.0.dir);
    let mut edit = Some(edit);
    let mut written = None;
    let result = storage.with_cfg_lock(SettingsScope::Global, FILE, &mut |current| {
      snapshot.refresh(&self.0.path, current.as_deref());
      edit.take()?(&mut snapshot.routes);
      let next = serde_json::to_string(&snapshot.routes).ok()?;
      if Some(&next) == current.as_ref() {
        return None;
      }
      written = Some(Sha256::digest(&next).into());
      Some(next)
    });
    if let (Ok(()), Some(hash)) = (result, written) {
      snapshot.revision = Revision::Written(hash);
    } else if let Some(edit) = edit {
      snapshot.refresh(&self.0.path, None);
      edit(&mut snapshot.routes);
    }
  }
}

#[cfg(test)]
#[path = "routes_tests.rs"]
mod tests;
